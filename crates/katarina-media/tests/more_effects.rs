//! 오디오 효과 둘째 묶음과 색·이미지 컨트롤 효과를 실제 FFmpeg로 그려, 소리와 픽셀이 FilmCraft의 식대로 바뀌는지 잰다.

use std::path::PathBuf;
use std::process::Command;

use katarina_core::{EditCommand, FxKind, MediaInfo, Project, RenderPlan, SeqFrame};
use katarina_media::decode::{audio_command, video_command};
use katarina_media::{FfmpegTools, probe};
use katarina_testkit as kit;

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

    /// FFmpeg로 임시 폴더에 파일을 만들고 읽는다.
    fn derive(&self, name: &str, args: &[&str]) -> MediaInfo {
        let out: PathBuf = self.dir.path().join(name);
        kit::run(
            Command::new(&self.tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y"])
                .args(args)
                .arg(&out),
        );
        probe(&self.tools, &out).unwrap()
    }

    /// 소리가 `expr`(`aevalsrc` 식, 두 채널 같은 것)이고 `sample_rate`인 4초 클립(영상은 회색).
    fn sound(&self, name: &str, expr: &str, sample_rate: u32) -> MediaInfo {
        self.derive(
            name,
            &[
                "-f",
                "lavfi",
                "-i",
                "color=c=gray:s=64x36:r=30:d=4",
                "-f",
                "lavfi",
                "-i",
                &format!("aevalsrc='{expr}|{expr}':s={sample_rate}:d=4"),
                "-c:v",
                "libx264",
                "-c:a",
                "pcm_f32le",
            ],
        )
    }

    /// 그림이 `source`(lavfi 영상 320×180)인 2초 클립. 소리는 0.5의 직류.
    fn picture(&self, name: &str, source: &str) -> MediaInfo {
        self.derive(
            name,
            &[
                "-f",
                "lavfi",
                "-i",
                &format!("{source},trim=duration=2"),
                "-f",
                "lavfi",
                "-i",
                "aevalsrc=0.5|0.5:s=48000:d=2",
                "-c:v",
                "libx264",
                "-qp",
                "0",
                "-pix_fmt",
                "yuv444p",
                "-c:a",
                "pcm_s16le",
            ],
        )
    }

    /// 왼쪽 반은 `left`, 오른쪽 반은 `right`(0xRRGGBB)인 그림.
    fn two_colours(&self, name: &str, left: u32, right: u32) -> MediaInfo {
        self.picture(
            name,
            &format!("color=c=0x{left:06X}:s=320x180:r=30,drawbox=x=160:y=0:w=160:h=180:color=0x{right:06X}:t=fill"),
        )
    }
}

/// V1·A1의 첫 클립에 효과 하나(`changes`만 기본값에서 바꾼 것)를 적용한 계획.
fn plan_with(info: &MediaInfo, kind: FxKind, changes: &[(usize, i32)]) -> RenderPlan {
    let mut project = Project::new();
    project.load_media(info.clone());
    let seq = project.sequence().unwrap();
    let track = match kind.track() {
        katarina_core::TrackKind::Video => &seq.video_tracks()[0],
        katarina_core::TrackKind::Audio => &seq.audio_tracks()[0],
    };
    let clip = track.clips()[0].id;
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
                at: katarina_core::SeqFrame(0),
            })
            .unwrap();
    }
    project.render_plan().unwrap()
}

/// 효과 하나를 건 소리(48 kHz 스테레오 인터리브, 처음부터).
fn sound_with(fx: &Fixture, info: &MediaInfo, kind: FxKind, changes: &[(usize, i32)]) -> Vec<f32> {
    let plan = plan_with(info, kind, changes);
    kit::f32_samples(&kit::run(
        &mut audio_command(&fx.tools, &plan, SeqFrame(0), 48_000).unwrap(),
    ))
}

/// 효과를 걸지 않은 소리.
fn dry(fx: &Fixture, info: &MediaInfo) -> Vec<f32> {
    sound_with(fx, info, FxKind::Amplify, &[])
}

/// 왼쪽 채널 `[from, to)`초의 실효값(dB).
fn window_db(sound: &[f32], from: f64, to: f64) -> f64 {
    let (a, b) = ((from * 48_000.0) as usize, (to * 48_000.0) as usize);
    let sum: f64 = (a..b).map(|i| f64::from(sound[2 * i]).powi(2)).sum();
    10.0 * (sum / (b - a) as f64).log10()
}

/// 1–3초(효과가 자리 잡은 뒤)의 실효값(dB).
fn middle_db(sound: &[f32]) -> f64 {
    window_db(sound, 1.0, 3.0)
}

/// RBJ 쿡북 2차 필터(`peak`, `hp`, `hs`)의 `f`에서의 크기(dB): FilmCraft `Coeffs::design`과 같은 식.
fn rbj_db(kind: &str, f0: f64, q: f64, gain_db: f64, f: f64, sr: f64) -> f64 {
    let a = 10f64.powf(gain_db / 40.0);
    let w0 = 2.0 * std::f64::consts::PI * f0 / sr;
    let (s, c) = w0.sin_cos();
    let alpha = s / (2.0 * q);
    let (b, d) = match kind {
        "peak" => (
            [1.0 + alpha * a, -2.0 * c, 1.0 - alpha * a],
            [1.0 + alpha / a, -2.0 * c, 1.0 - alpha / a],
        ),
        "hp" => (
            [(1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0],
            [1.0 + alpha, -2.0 * c, 1.0 - alpha],
        ),
        _ => {
            let k = 2.0 * a.sqrt() * alpha;
            (
                [
                    a * ((a + 1.0) + (a - 1.0) * c + k),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * c),
                    a * ((a + 1.0) + (a - 1.0) * c - k),
                ],
                [
                    (a + 1.0) - (a - 1.0) * c + k,
                    2.0 * ((a - 1.0) - (a + 1.0) * c),
                    (a + 1.0) - (a - 1.0) * c - k,
                ],
            )
        }
    };
    let w = 2.0 * std::f64::consts::PI * f / sr;
    let at = |k: [f64; 3]| {
        let re = k[0] + k[1] * w.cos() + k[2] * (2.0 * w).cos();
        let im = -k[1] * w.sin() - k[2] * (2.0 * w).sin();
        re.hypot(im)
    };
    20.0 * (at(b) / at(d)).log10()
}

/// FilmCraft의 압축기(채널을 묶은 순간 피크, 단단한 무릎, 이득을 dB로 어택·릴리스 시간 상수로 다듬는다)를 `x`(한
/// 채널)에 건 것.
fn filmcraft_compressor(x: &[f32], threshold: f64, ratio: f64, attack: f64, release: f64) -> Vec<f32> {
    let coef = |ms: f64| (-1.0 / (ms * 0.001 * 48_000.0)).exp();
    let (a, r) = (coef(attack), coef(release));
    let mut env = 0.0f64;
    x.iter()
        .map(|&v| {
            let l = 20.0 * f64::from(v.abs()).max(1e-10).log10();
            let target = ((threshold - l) * (1.0 - 1.0 / ratio)).min(0.0);
            let c = if target < env { a } else { r };
            env = c * env + (1.0 - c) * target;
            (f64::from(v) * 10f64.powf(env / 20.0)) as f32
        })
        .collect()
}

/// FilmCraft 다이내믹의 익스팬더(임계값 아래를 (임계값 − 레벨)·(비율 − 1)만큼, 최대 60 dB 줄인다. 줄일 때 1 ms,
/// 되돌릴 때 80 ms)를 `x`에 건 것.
fn filmcraft_expander(x: &[f32], threshold: f64, ratio: f64) -> Vec<f32> {
    let coef = |ms: f64| (-1.0 / (ms * 0.001 * 48_000.0)).exp();
    let (down, up) = (coef(1.0), coef(80.0));
    let mut env = 0.0f64;
    x.iter()
        .map(|&v| {
            let l = 20.0 * f64::from(v.abs()).max(1e-10).log10();
            let target = if l >= threshold {
                0.0
            } else {
                ((l - threshold) * (ratio - 1.0)).max(-60.0)
            };
            let c = if target < env { down } else { up };
            env = c * env + (1.0 - c) * target;
            (f64::from(v) * 10f64.powf(env / 20.0)) as f32
        })
        .collect()
}

/// FilmCraft의 진공관 모델 컴프레서(5 ms RMS 감지, 10 dB 무릎, 소리에 따라 느려지는 릴리스, tanh 포화)를 `x`에 건 것.
fn filmcraft_tube(x: &[f32], threshold: f32, ratio: f32, attack: f32, release: f32) -> Vec<f32> {
    let coef = |ms: f32| (-1.0 / (ms * 0.001 * 48_000.0)).exp();
    let (rms_c, slow_c, att, rel) = (coef(5.0), coef(1500.0), coef(attack), coef(release));
    let (mut ms, mut slow, mut env) = (0.0f32, 0.0f32, 0.0f32);
    x.iter()
        .map(|&v| {
            ms = rms_c * ms + (1.0 - rms_c) * v * v;
            let l = 10.0 * ms.max(1e-20).log10();
            let d = l - threshold;
            let out = if 2.0 * d.abs() <= 10.0 {
                l + (1.0 / ratio - 1.0) * (d + 5.0).powi(2) / 20.0
            } else if d > 0.0 {
                threshold + d / ratio
            } else {
                l
            };
            slow = slow_c * slow + (1.0 - slow_c) * env;
            let r = (rel + (slow / -20.0).clamp(0.0, 1.0) * (1.0 - rel) * 0.5).min(0.999_999);
            let c = if out - l < env { att } else { r };
            env = c * env + (1.0 - c) * (out - l);
            let y = v * 10f32.powf(env / 20.0);
            (0.5 * y).tanh() / 0.5
        })
        .collect()
}

/// FilmCraft 왜곡의 곡선 `shape`과 20 Hz 직류 차단(y = x − x₁ + R·y₁)을 `x`에 건 것.
fn filmcraft_shaped(x: &[f32], shape: impl Fn(f64) -> f64) -> Vec<f32> {
    let r = 1.0 - 2.0 * std::f64::consts::PI * 20.0 / 48_000.0;
    let (mut x1, mut y1) = (0.0f64, 0.0f64);
    x.iter()
        .map(|v| {
            let s = shape(f64::from(*v));
            y1 = s - x1 + r * y1;
            x1 = s;
            y1 as f32
        })
        .collect()
}

fn rms_db(x: &[f32]) -> f64 {
    10.0 * (x.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / x.len() as f64).log10()
}

fn left(sound: &[f32]) -> Vec<f32> {
    sound.iter().step_by(2).copied().collect()
}

#[test]
fn notch_filter_cuts_its_frequency_like_filmcrafts_cut_filter() {
    let fx = Fixture::new();
    // 노치 1을 켜고 1 kHz, −30 dB(좁게, Q 8): 1 kHz는 30 dB, 1.1 kHz는 1.54 dB 준다(FilmCraft의 컷 필터).
    let on = [(0, 1), (1, 1000), (2, -300)];
    for (hz, want) in [(1000, -30.0), (1100, -1.54)] {
        let tone = fx.sound(&format!("tone{hz}.mov"), &format!("0.3*sin(2*PI*{hz}*t)"), 48_000);
        let cut = middle_db(&sound_with(&fx, &tone, FxKind::NotchFilter, &on)) - middle_db(&dry(&fx, &tone));
        assert!((cut - want).abs() < 0.2, "{hz} Hz: {cut}");
        // 꺼 두면 그대로다.
        let off = middle_db(&sound_with(&fx, &tone, FxKind::NotchFilter, &[(1, 1000), (2, -300)]));
        assert!((off - middle_db(&dry(&fx, &tone))).abs() < 0.01);
    }
}

#[test]
fn distortion_shapes_the_wave_with_filmcrafts_curve() {
    let fx = Fixture::new();
    let tone = fx.sound("tone.mov", "0.5*sin(2*PI*500*t)", 48_000);
    let clean = left(&dry(&fx, &tone));
    // 드라이브 12 dB(× 3.98): 곡선마다 FilmCraft의 식(곡선, 그 뒤 20 Hz 직류 차단)과 같다.
    let drive = 10f64.powf(12.0 / 20.0);
    let (a, b) = (48_000, 3 * 48_000);
    let tube = |v: f64| if v >= 0.0 { v.tanh() } else { (1.6 * v).tanh() / 1.6 };
    let curves: [(i32, &dyn Fn(f64) -> f64); 4] = [
        (0, &|v| (drive * v).tanh()),
        (1, &|v| (drive * v).clamp(-1.0, 1.0)),
        (2, &|v| tube(drive * v)),
        (3, &|v| (drive * v).sin()),
    ];
    for (curve, shape) in curves {
        let want = filmcraft_shaped(&clean, shape);
        let wet = left(&sound_with(&fx, &tone, FxKind::Distortion, &[(1, curve)]));
        let worst = (a..b).map(|i| (wet[i] - want[i]).abs()).fold(0.0f32, f32::max);
        assert!(worst < 0.002, "curve {curve} differs by {worst}");
    }
    // 비대칭 50 %: 곡선(d·x + 0.25) − 곡선(0.25).
    let want = filmcraft_shaped(&clean, |v| (drive * v + 0.25).tanh() - 0.25f64.tanh());
    let wet = left(&sound_with(&fx, &tone, FxKind::Distortion, &[(2, 50)]));
    let worst = (a..b).map(|i| (wet[i] - want[i]).abs()).fold(0.0f32, f32::max);
    assert!(worst < 0.002, "asymmetric differs by {worst}");
    // 믹스 50 %·출력 −6 dB는 원래 소리 반과 젖은 소리 × 0.25다.
    let want = filmcraft_shaped(&clean, |v| (drive * v).tanh());
    let half = left(&sound_with(&fx, &tone, FxKind::Distortion, &[(4, -60), (5, 50)]));
    let worst = (a..b)
        .map(|i| (half[i] - (0.5 * clean[i] + 0.5 * 0.501_187 * want[i])).abs())
        .fold(0.0f32, f32::max);
    assert!(worst < 0.002, "mixed differs by {worst}");
    // 톤 2 kHz: 한 극 로우패스가 500 Hz의 배음을 줄인다(에너지가 준다).
    let dull = middle_db(&sound_with(&fx, &tone, FxKind::Distortion, &[(3, 2000)]));
    assert!(dull < rms_db(&want[a..b]) - 0.3, "tone {dull}");
}

#[test]
fn vocal_enhancer_and_enhance_speech_apply_filmcrafts_voicing() {
    let fx = Fixture::new();
    let sr = 48_000.0;
    // 음악 모드는 EQ뿐이다: 1.5 kHz는 −4 dB 피크와 나머지 둘의 몫만큼.
    let tone = fx.sound("tone.mov", "0.1*sin(2*PI*1500*t)", 48_000);
    let music = middle_db(&sound_with(&fx, &tone, FxKind::VocalEnhancer, &[(0, 2)])) - middle_db(&dry(&fx, &tone));
    let want = rbj_db("hp", 40.0, 0.707, 0.0, 1500.0, sr)
        + rbj_db("peak", 1500.0, 0.7, -4.0, 1500.0, sr)
        + rbj_db("peak", 3500.0, 1.0, -2.0, 1500.0, sr);
    assert!((music - want).abs() < 0.05, "music {music} (want {want})");
    // 남성 모드: 3 kHz +3 dB의 조용한 소리(−26 dBFS)는 압축되지 않는다.
    let quiet = fx.sound("quiet.mov", "0.05*sin(2*PI*3000*t)", 48_000);
    let male = middle_db(&sound_with(&fx, &quiet, FxKind::VocalEnhancer, &[])) - middle_db(&dry(&fx, &quiet));
    let want = rbj_db("hp", 80.0, 0.707, 0.0, 3000.0, sr)
        + rbj_db("peak", 250.0, 1.0, -3.0, 3000.0, sr)
        + rbj_db("peak", 3000.0, 1.0, 3.0, 3000.0, sr)
        + rbj_db("hs", 10_000.0, 0.707, 1.5, 3000.0, sr);
    assert!((male - want).abs() < 0.05, "male {male} (want {want})");
    // 큰 소리(피크 −2 dBFS)는 −18 dB 위를 2:1로 누른다.
    let loud = fx.sound("loud.mov", "0.8*sin(2*PI*3000*t)", 48_000);
    let pressed = middle_db(&sound_with(&fx, &loud, FxKind::VocalEnhancer, &[])) - middle_db(&dry(&fx, &loud));
    assert!(pressed < want - 5.0, "compressed {pressed}");

    // 음성 향상(저음): −40 dBFS의 2.5 kHz는 EQ(+4 dB 존재감)와 +3 dB만 받는다(익스팬더·컴프레서 사이). 믹스 50 %면
    // 원래 소리와 반씩 섞인다.
    let voice = fx.sound("voice.mov", "0.01*sin(2*PI*2500*t)", 48_000);
    let base = middle_db(&dry(&fx, &voice));
    let eq = rbj_db("hp", 80.0, std::f64::consts::FRAC_1_SQRT_2, 0.0, 2500.0, sr)
        + rbj_db("peak", 250.0, 1.0, -3.0, 2500.0, sr)
        + rbj_db("peak", 2500.0, 1.0, 4.0, 2500.0, sr)
        + rbj_db("hs", 10_000.0, std::f64::consts::FRAC_1_SQRT_2, 2.0, 2500.0, sr)
        + 3.0;
    let full = middle_db(&sound_with(&fx, &voice, FxKind::EnhanceSpeech, &[])) - base;
    assert!((full - eq).abs() < 0.3, "enhanced {full} (want {eq})");
    let half = middle_db(&sound_with(&fx, &voice, FxKind::EnhanceSpeech, &[(0, 500)])) - base;
    let want = 20.0 * ((1.0 + 10f64.powf(eq / 20.0)) / 2.0).log10();
    assert!((half - want).abs() < 0.3, "half {half} (want {want})");
    // −60 dBFS 아래는 익스팬더가 줄인다.
    let hiss = fx.sound("hiss.mov", "0.001*sin(2*PI*2500*t)", 48_000);
    let expanded = middle_db(&sound_with(&fx, &hiss, FxKind::EnhanceSpeech, &[])) - middle_db(&dry(&fx, &hiss));
    assert!(expanded < eq - 10.0, "expanded {expanded}");
}

#[test]
fn click_remover_repairs_clicks_and_keeps_the_tone() {
    let fx = Fixture::new();
    // 300 Hz 사인파에 0.25초마다 0.6 크기의 딸깍 소리 두 샘플.
    let clicks = fx.sound(
        "clicks.mov",
        "0.2*sin(2*PI*300*t)+0.6*lt(mod(n,12000),2)*gt(n,100)",
        48_000,
    );
    let clean = fx.sound("clean.mov", "0.2*sin(2*PI*300*t)", 48_000);
    let (dirty, reference) = (left(&dry(&fx, &clicks)), left(&dry(&fx, &clean)));
    let repaired = left(&sound_with(&fx, &clicks, FxKind::ClickRemover, &[]));
    let error = |x: &[f32]| {
        (48_000..3 * 48_000)
            .map(|i| (x[i] - reference[i]).abs())
            .fold(0.0f32, f32::max)
    };
    assert!(error(&dirty) > 0.5, "the clicks are there");
    assert!(error(&repaired) < 0.15, "repaired to {}", error(&repaired));
    // 딸깍 소리가 없으면 소리는 거의 그대로다.
    let kept = left(&sound_with(&fx, &clean, FxKind::ClickRemover, &[]));
    assert!(error(&kept) < 0.01, "clean tone changed by {}", error(&kept));
}

#[test]
fn compressors_follow_filmcrafts_gain_curves() {
    let fx = Fixture::new();
    let tone = fx.sound("tone.mov", "0.5*sin(2*PI*1000*t)", 48_000);
    let dry_db = middle_db(&dry(&fx, &tone));
    let change = |kind, changes: &[(usize, i32)]| middle_db(&sound_with(&fx, &tone, kind, changes)) - dry_db;
    let clean = left(&dry(&fx, &tone));

    // 다이내믹 기본값(컴프레서 −20 dB, 2:1, 10·100 ms): FilmCraft의 식으로 돌린 것과 1 dB 안.
    let want = rms_db(&filmcraft_compressor(&clean, -20.0, 2.0, 10.0, 100.0)[48_000..3 * 48_000]) - dry_db;
    let dynamics = change(FxKind::Dynamics, &[]);
    assert!((dynamics - want).abs() < 1.0, "dynamics {dynamics} (want {want})");
    // 자동 메이크업: −0.5 × −20 × (1 − 1/2) = +5 dB. 출력 게인 −3 dB.
    let made_up = change(FxKind::Dynamics, &[(10, 1), (19, -30)]);
    assert!((made_up - dynamics - 2.0).abs() < 0.1, "makeup {made_up}");
    // 리미터 −12 dB(소프트 클립 없이): 피크가 0.25를 넘지 않는다.
    let limited = left(&sound_with(
        &fx,
        &tone,
        FxKind::Dynamics,
        &[(5, 0), (15, 1), (16, -120)],
    ));
    let peak = limited[48_000..3 * 48_000].iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(peak <= 0.2512 && peak > 0.24, "limited peak {peak}");
    // 소프트 클립: 0.5는 임계값 0.5의 반(0.25)부터 둥글게 눌려 0.5 아래다.
    let soft = left(&sound_with(
        &fx,
        &tone,
        FxKind::Dynamics,
        &[(5, 0), (15, 1), (16, -60), (18, 1)],
    ));
    let peak = soft[48_000..3 * 48_000].iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(peak < 0.5 && peak > 0.4, "soft clipped peak {peak}");
    // 자동 게이트(−50 dB): −60 dBFS의 조용한 소리는 80 dB 줄어든다.
    let quiet = fx.sound("quiet.mov", "0.001*sin(2*PI*1000*t)", 48_000);
    let gated = middle_db(&sound_with(&fx, &quiet, FxKind::Dynamics, &[(0, 1), (5, 0)])) - middle_db(&dry(&fx, &quiet));
    assert!(gated < -70.0, "gated {gated}");
    // 익스팬더(−40 dB, 2:1): −60 dBFS의 사인파는 적어도 정적인 20 dB보다 더 줄어든다. FilmCraft는 순간 레벨의 이득을
    // dB로 다듬어 0을 지날 때마다 더 깊이 줄이고(52 dB), FFmpeg는 레벨을 다듬어 덜 줄인다(37 dB, 가깝게만 맞는다).
    let quiet_dry = dry(&fx, &quiet);
    let want = rms_db(&filmcraft_expander(&left(&quiet_dry), -40.0, 2.0)[48_000..3 * 48_000]) - middle_db(&quiet_dry);
    let expanded = middle_db(&sound_with(
        &fx,
        &quiet,
        FxKind::Dynamics,
        &[(5, 0), (12, 1), (13, -400)],
    )) - middle_db(&quiet_dry);
    assert!(
        expanded < -30.0 && expanded > want,
        "expanded {expanded} (FilmCraft {want})"
    );

    // 진공관 모델 컴프레서(−20 dB, 4:1, RMS −9 dBFS): FilmCraft의 식으로 돌린 것과 2 dB 안(FFmpeg에는 소리에 따라
    // 느려지는 릴리스가 없다).
    let want = rms_db(&filmcraft_tube(&clean, -20.0, 4.0, 10.0, 100.0)[48_000..3 * 48_000]) - dry_db;
    let tube = change(FxKind::TubeCompressor, &[]);
    assert!((tube - want).abs() < 2.0, "tube {tube} (want {want})");
    // 조용한 소리(−40 dBFS)는 포화만 받아 그대로다.
    let soft_tone = fx.sound("soft.mov", "0.01*sin(2*PI*1000*t)", 48_000);
    let kept = middle_db(&sound_with(&fx, &soft_tone, FxKind::TubeCompressor, &[])) - middle_db(&dry(&fx, &soft_tone));
    assert!(kept.abs() < 0.05, "quiet tube {kept}");
}

#[test]
fn multiband_compressor_splits_compresses_and_solos_bands() {
    let fx = Fixture::new();
    // −30 dBFS의 1 kHz(밴드 2, 임계값 −18 dB 아래): 밴드 2의 게인 +6 dB만 듣는다.
    let tone = fx.sound("tone.mov", "0.0316*sin(2*PI*1000*t)", 48_000);
    let base = middle_db(&dry(&fx, &tone));
    let change =
        |changes: &[(usize, i32)]| middle_db(&sound_with(&fx, &tone, FxKind::MultibandCompressor, changes)) - base;
    let band = |k: usize, i: usize| 3 + 7 * k + i;
    // 압축이 없어도 크로스오버를 지나 더한 소리는 평평하다.
    let flat = change(&[(31, 1)]);
    assert!((flat - 0.1).abs() < 0.05, "crossover sum {flat}");
    // 1 kHz는 2 kHz 크로스오버(LR4)의 아래 밴드에 1/(1 + 2⁻⁴)만큼, 위 밴드에 나머지만큼 있다(같은 위상).
    let boosted = change(&[(band(1, 4), 60)]);
    let low = 1.0 / (1.0 + 0.5f64.powi(4));
    let want = 20.0 * (low * 10f64.powf(6.0 / 20.0) + (1.0 - low)).log10();
    assert!((boosted - want).abs() < 0.05, "band 2 gain {boosted} (want {want})");
    // 밴드 4만 솔로면 1 kHz는 거의 사라진다. 밴드 2를 바이패스하면 그 밴드의 게인을 듣지 않는다.
    let solo = change(&[(band(3, 5), 1)]);
    assert!(solo < -40.0, "solo band 4 {solo}");
    let bypassed = change(&[(band(1, 4), 60), (band(1, 6), 1), (31, 1)]);
    assert!((bypassed - 0.1).abs() < 0.05, "bypassed {bypassed}");
    // 큰 소리(−6 dBFS)는 밴드 2에서 −18 dB 위를 3:1로 누른다. 채널 연결을 꺼도 같은 두 채널이라 같다.
    let loud = fx.sound("loud.mov", "0.5*sin(2*PI*1000*t)", 48_000);
    let pressed = middle_db(&sound_with(&fx, &loud, FxKind::MultibandCompressor, &[])) - middle_db(&dry(&fx, &loud));
    let want = rms_db(&filmcraft_compressor(&left(&dry(&fx, &loud)), -18.0, 3.0, 10.0, 100.0)[48_000..3 * 48_000])
        - middle_db(&dry(&fx, &loud));
    assert!((pressed - want).abs() < 1.5, "pressed {pressed} (want {want})");
    let unlinked =
        middle_db(&sound_with(&fx, &loud, FxKind::MultibandCompressor, &[(35, 0)])) - middle_db(&dry(&fx, &loud));
    assert!((unlinked - pressed).abs() < 0.05, "unlinked {unlinked}");
    // 리미터 −12 dB.
    let limited = left(&sound_with(
        &fx,
        &loud,
        FxKind::MultibandCompressor,
        &[(32, 1), (33, -120)],
    ));
    let peak = limited[48_000..3 * 48_000].iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(peak <= 0.2512, "limited peak {peak}");
}

#[test]
fn graphic_and_fft_equalizers_set_their_band_gains() {
    let fx = Fixture::new();
    let tone = fx.sound("tone.mov", "0.1*sin(2*PI*1000*t)", 48_000);
    let base = middle_db(&dry(&fx, &tone));
    // 20밴드의 1 kHz(11번째)와 30밴드의 1 kHz(17번째) +12 dB, 마스터 −3 dB.
    for (kind, band, master) in [(FxKind::GraphicEq20, 10, 20), (FxKind::GraphicEq30, 16, 30)] {
        let boost = middle_db(&sound_with(&fx, &tone, kind, &[(band, 120), (master, -30)])) - base;
        assert!((boost - 9.0).abs() < 0.1, "{kind:?}: {boost}");
    }
    // 22.4 kHz 밴드는 44.1 kHz에서 빠지지 않고 21.6 kHz(0.49 × 44.1 kHz)로 듣는다.
    let high = fx.sound("high.mov", "0.1*sin(2*PI*21609*t)", 44_100);
    let boost = middle_db(&sound_with(&fx, &high, FxKind::GraphicEq20, &[(19, 120)])) - middle_db(&dry(&fx, &high));
    assert!((boost - 12.0).abs() < 0.5, "22.4 kHz band {boost}");

    // FFT 필터: 점 5(1.5 kHz) −20 dB. 1 kHz는 600 Hz(0 dB)와의 사이를 로그 주파수의 부드러운 계단으로 이은
    // 곳이다(t = 0.5575 → −11.72 dB). 선형 보간이면 −11.15 dB.
    let smooth = middle_db(&sound_with(&fx, &tone, FxKind::FftFilter, &[(9, -200)])) - base;
    assert!((smooth + 11.72).abs() < 0.3, "smooth {smooth}");
    let linear = middle_db(&sound_with(&fx, &tone, FxKind::FftFilter, &[(9, -200), (16, 0)])) - base;
    assert!((linear + 11.15).abs() < 0.3, "linear {linear}");
    // 늦지 않는다: 딸깍 소리가 제자리에 있다.
    let click = fx.sound("click.mov", "if(eq(n,48000),0.8,0)", 48_000);
    let out = left(&sound_with(&fx, &click, FxKind::FftFilter, &[(15, -60)]));
    let at = (0..out.len())
        .max_by(|a, b| out[*a].abs().total_cmp(&out[*b].abs()))
        .unwrap();
    assert_eq!(at, 48_000);
}

#[test]
fn volume_effect_changes_the_level_unless_bypassed() {
    let fx = Fixture::new();
    let tone = fx.sound("tone.mov", "0.4*sin(2*PI*440*t)", 48_000);
    let base = middle_db(&dry(&fx, &tone));
    let level = |changes: &[(usize, i32)]| middle_db(&sound_with(&fx, &tone, FxKind::Volume, changes)) - base;
    assert!((level(&[(1, -60)]) + 6.0).abs() < 0.01);
    assert!((level(&[(1, 120)]) - 12.0).abs() < 0.01);
    assert!(level(&[(0, 1), (1, -60)]).abs() < 0.01, "bypassed");
    assert!(level(&[(1, -960)]) < -100.0, "silent");
}

/// FilmCraft의 코러스/플랜저(트랜지언스 없음)를 같은 두 채널 `x`에 건 것(왼쪽, 오른쪽).
fn filmcraft_chorus_flanger(
    x: &[f32],
    flanger: bool,
    speed: f64,
    width: f32,
    intensity: f32,
    mix: f32,
) -> [Vec<f32>; 2] {
    let sr = 48_000.0f32;
    let len = (0.05 * sr) as usize + 3;
    let ms = sr * 0.001;
    let g = if flanger { 0.95 * intensity } else { 0.6 * intensity };
    let mut lines = [vec![0f32; len], vec![0f32; len]];
    let mut w = [0usize; 2];
    let read = |buf: &[f32], w: usize, d: f32| {
        let d = d.clamp(0.0, (len - 3) as f32);
        let (di, frac) = (d.floor() as usize, d - d.floor());
        let i0 = (w + len - 1 - di) % len;
        let i1 = if i0 == 0 { len - 1 } else { i0 - 1 };
        buf[i0] + (buf[i1] - buf[i0]) * frac
    };
    let tri = |p: f64| (if p < 0.5 { 2.0 * p } else { 2.0 - 2.0 * p }) as f32;
    let sine = |p: f64| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * p).cos()) as f32;
    let mut out = [Vec::new(), Vec::new()];
    let mut phase = 0.0f64;
    for &v in x {
        for ch in 0..2 {
            let off = ch as f64 * 0.25;
            let y = if flanger {
                read(&lines[ch], w[ch], (0.3 + 4.7 * width * tri((phase + off).fract())) * ms)
            } else {
                (0..3)
                    .map(|k| {
                        let p = (phase + off + f64::from(k) / 3.0).fract();
                        read(&lines[ch], w[ch], (15.0 + 20.0 * width * sine(p)) * ms)
                    })
                    .sum::<f32>()
                    / 3.0
            };
            lines[ch][w[ch]] = v + g * y;
            w[ch] = (w[ch] + 1) % len;
            out[ch].push(v + mix * (y - v));
        }
        phase = (phase + speed / 48_000.0).fract();
    }
    out
}

#[test]
fn chorus_flanger_follows_filmcrafts_modulated_delay() {
    let fx = Fixture::new();
    // 소리마다 다른 사인파 셋의 합(되먹임이 고르게 울리도록).
    let expr = "0.2*sin(2*PI*220*t)+0.15*sin(2*PI*1330*t)+0.1*sin(2*PI*3170*t)";
    let music = fx.sound("music.mov", expr, 48_000);
    let x = left(&dry(&fx, &music));
    let compare = |changes: &[(usize, i32)], flanger: bool, width: f32, intensity: f32| {
        let got = sound_with(&fx, &music, FxKind::ChorusFlanger, changes);
        let want = filmcraft_chorus_flanger(&x, flanger, 0.8, width, intensity, 0.5);
        let (a, b) = (48_000, 3 * 48_000);
        let mut err = 0.0f64;
        let mut sig = 0.0f64;
        for ch in 0..2 {
            for i in a..b {
                err += f64::from(got[2 * i + ch] - want[ch][i]).powi(2);
                sig += f64::from(want[ch][i]).powi(2);
            }
        }
        10.0 * (err / sig).log10()
    };
    // 플랜저(너비 50 %, 강도 30 %): FilmCraft와의 차이가 소리보다 23 dB 넘게 작다(9.1에서 −26 dB, 지연의 최소를 정수
    // 샘플로 맞추는 만큼 다르다).
    let flanger = compare(&[(0, 1)], true, 0.5, 0.3);
    assert!(flanger < -23.0, "flanger differs by {flanger} dB");
    // 코러스(너비 50 %, 깊이 10 ms까지): 목소리마다 되먹임이 따로라 덜 맞는다(−21 dB).
    let chorus = compare(&[], false, 0.5, 0.3);
    assert!(chorus < -18.0, "chorus differs by {chorus} dB");
    // 믹스 0이면 그대로다.
    let none = sound_with(&fx, &music, FxKind::ChorusFlanger, &[(5, 0)]);
    assert_eq!(none, dry(&fx, &music));
}

#[test]
fn surround_reverb_adds_a_tail_that_survives_a_late_start() {
    let fx = Fixture::new();
    // 1초에 0.8 크기의 딸깍 소리.
    let click = fx.sound("click.mov", "if(eq(n,48000),0.8,0)", 48_000);
    let sound = sound_with(&fx, &click, FxKind::SurroundReverb, &[]);
    assert_eq!(sound.len(), 4 * 48_000 * 2);
    // 드라이 80 %: 딸깍 소리는 제자리에 0.64로 남고(초기 반사는 7 ms 뒤), 앞은 조용하다.
    assert!((sound[2 * 48_000] - 0.64).abs() < 0.01, "{}", sound[2 * 48_000]);
    assert!(window_db(&sound, 0.0, 0.99) < -90.0);
    let tail = window_db(&sound, 1.1, 1.6);
    assert!(tail > -80.0 && tail < -15.0, "tail {tail}");
    // 웻 0이면 드라이만큼(볼륨), 드라이 100 %까지면 그대로다.
    let quiet = sound_with(&fx, &click, FxKind::SurroundReverb, &[(10, 0)]);
    assert!((quiet[2 * 48_000] - 0.64).abs() < 1e-4 && window_db(&quiet, 1.1, 1.6) < -120.0);
    // 딸깍 소리 뒤(1.5초)부터 재생해도 앞 소리의 잔향이 같다(앞당겨 듣는다).
    let plan = plan_with(&click, FxKind::SurroundReverb, &[]);
    let late = kit::f32_samples(&kit::run(
        &mut audio_command(&fx.tools, &plan, SeqFrame(45), 48_000).unwrap(),
    ));
    let worst = late
        .iter()
        .zip(&sound[45 * 1600 * 2..])
        .take(48_000)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(worst < 1e-4, "a late start differs by {worst}");
}

/// 계획의 10번째 프레임(320×180, 검은 바탕에 얹은 것)의 RGBA.
fn frame(fx: &Fixture, plan: &RenderPlan) -> Vec<[u8; 4]> {
    let segment = plan.frame_at(SeqFrame(10)).unwrap();
    let raw = kit::run(&mut video_command(&fx.tools, plan, &[segment], (320, 180)).unwrap());
    raw.as_chunks::<4>().0.to_vec()
}

/// 효과 하나를 건 그림.
fn picture_with(fx: &Fixture, info: &MediaInfo, kind: FxKind, changes: &[(usize, i32)]) -> Vec<[u8; 4]> {
    frame(fx, &plan_with(info, kind, changes))
}

/// 효과가 없는 그림.
fn plain(fx: &Fixture, info: &MediaInfo) -> Vec<[u8; 4]> {
    let mut project = Project::new();
    project.load_media(info.clone());
    frame(fx, &project.render_plan().unwrap())
}

/// (x, y) 픽셀.
fn at(g: &[[u8; 4]], x: usize, y: usize) -> [u8; 4] {
    g[y * 320 + x]
}

/// 픽셀의 RGB(0–1).
fn unit(p: [u8; 4]) -> [f64; 3] {
    [0, 1, 2].map(|i| f64::from(p[i]) / 255.0)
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
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// 픽셀의 RGB가 `want`(0–1)와 `tolerance` 코드 안인지.
/// x86의 FFmpeg(같은 9.1)는 반올림이 조금 달라 Windows CI에서 1–2 코드 더 어긋난다. 한도는 macOS(ARM)에서
/// 원래대로 보고, x86에서는 이만큼 더 둔다.
const X86_SLACK: f64 = if cfg!(target_arch = "x86_64") { 1.0 } else { 0.0 };

fn near(got: [u8; 4], want: [f64; 3], tolerance: f64) -> bool {
    (0..3).all(|i| (f64::from(got[i]) - 255.0 * want[i].clamp(0.0, 1.0)).abs() <= tolerance)
}

#[test]
fn extract_keys_on_linear_light_luma() {
    let fx = Fixture::new();
    // 왼쪽 빨강(FilmCraft의 휘도 enc(0.2126) = 127, 감마 휘도라면 54), 오른쪽 회색 128.
    let info = fx.two_colours("red.mov", 0xFF0000, 0x808080);
    let white = [1.0; 3];
    let g = picture_with(&fx, &info, FxKind::Extract, &[]);
    assert!(
        near(at(&g, 40, 90), white, 0.0) && near(at(&g, 280, 90), white, 0.0),
        "{:?} {:?}",
        at(&g, 40, 90),
        at(&g, 280, 90)
    );
    // 검정 입력 레벨 120: 빨강(127)도 회색도 안쪽이다. 130이면 둘 다 밖(검정)이고, 반전하면 흰색이다.
    let g = picture_with(&fx, &info, FxKind::Extract, &[(0, 120)]);
    assert!(near(at(&g, 40, 90), white, 0.0), "red {:?}", at(&g, 40, 90));
    let g = picture_with(&fx, &info, FxKind::Extract, &[(0, 130)]);
    assert!(near(at(&g, 40, 90), [0.0; 3], 0.0) && near(at(&g, 280, 90), [0.0; 3], 0.0));
    let g = picture_with(&fx, &info, FxKind::Extract, &[(0, 130), (3, 1)]);
    assert!(near(at(&g, 280, 90), white, 0.0));
    // 흰색 입력 레벨 132, 부드러움 10: 회색은 (132/255 − 128/255)/0.0201 = 0.78, 선형 빛이라 인코딩해 229.
    let grey = unit(at(&plain(&fx, &info), 280, 90))[0];
    let v = ((132.0 / 255.0 - grey) / 0.0201).clamp(0.0, 1.0);
    let g = picture_with(&fx, &info, FxKind::Extract, &[(1, 132), (2, 100)]);
    assert!(near(at(&g, 280, 90), [enc(v); 3], 3.0), "soft {:?}", at(&g, 280, 90));
}

#[test]
fn blurs_by_channel_and_down_the_lines() {
    let fx = Fixture::new();
    // 왼쪽 반은 밝고(200) 오른쪽 반은 어둡다(50).
    let split = fx.two_colours("split.mov", 0xC8C8C8, 0x323232);
    // 빨강 흐림 20(표준 편차 10): 경계의 빨강만 번지고 초록은 그대로다. 가장자리를 반복하지 않으면 그림 밖을
    // 투명으로 봐 가장자리의 빨강이 어두워진다(투명도는 그대로).
    let g = picture_with(&fx, &split, FxKind::ChannelBlur, &[(0, 200)]);
    let edge = at(&g, 158, 90);
    assert!(
        (100..170).contains(&edge[0]) && (edge[1] as i32 - 200).abs() <= 2,
        "{edge:?}"
    );
    assert!(
        at(&g, 0, 90)[0] < 140 && (at(&g, 0, 90)[1] as i32 - 200).abs() <= 2,
        "{:?}",
        at(&g, 0, 90)
    );
    let g = picture_with(&fx, &split, FxKind::ChannelBlur, &[(0, 200), (4, 1)]);
    assert!(
        (at(&g, 0, 90)[0] as i32 - 200).abs() <= 2,
        "repeated {:?}",
        at(&g, 0, 90)
    );
    // 알파 흐림: 가장자리가 반쯤 투명해져(검은 바탕) 어둡다. 가로만이면 위아래 가장자리는 그대로다.
    let g = picture_with(&fx, &split, FxKind::ChannelBlur, &[(3, 200), (5, 1)]);
    assert!(
        at(&g, 0, 90)[1] < 140 && (at(&g, 40, 0)[1] as i32 - 200).abs() <= 2,
        "{:?}",
        at(&g, 0, 90)
    );

    // 인터레이스 깜박임 줄이기(부드러움 5): 위아래 경계는 번지고 좌우 경계는 그대로다.
    let rows = fx.picture(
        "rows.mov",
        "color=c=0xC8C8C8:s=320x180:r=30,drawbox=x=0:y=90:w=320:h=90:color=0x323232:t=fill",
    );
    let g = picture_with(&fx, &rows, FxKind::ReduceInterlaceFlicker, &[(0, 500)]);
    assert!((90..170).contains(&at(&g, 160, 89)[1]), "{:?}", at(&g, 160, 89));
    assert!((at(&g, 160, 40)[1] as i32 - 200).abs() <= 2);
    let g = picture_with(&fx, &split, FxKind::ReduceInterlaceFlicker, &[(0, 500)]);
    assert!((at(&g, 158, 90)[1] as i32 - 200).abs() <= 2 && (at(&g, 161, 90)[1] as i32 - 50).abs() <= 2);
}

#[test]
fn colour_corrections_follow_filmcrafts_formulas() {
    let fx = Fixture::new();
    // 왼쪽 주황(200, 100, 50), 오른쪽 회색 128.
    let info = fx.two_colours("orange.mov", 0xC86432, 0x808080);
    let dry = plain(&fx, &info);
    let (orange, grey) = (unit(at(&dry, 40, 90)), unit(at(&dry, 280, 90)));
    let luma = |c: [f64; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];

    // ASC CDL: 빨강 기울기 2, 초록 오프셋 −0.25, 파랑 파워 2.
    let g = picture_with(&fx, &info, FxKind::AscCdl, &[(0, 2000), (4, -250), (8, 2000)]);
    let want = [(grey[0] * 2.0).min(1.0), grey[1] - 0.25, grey[2] * grey[2]];
    assert!(near(at(&g, 280, 90), want, 1.0), "cdl {:?}", at(&g, 280, 90));
    // 채도 0은 휘도(감마 값)의 회색, 채도 5(LUT로 굽는다)는 휘도에서 다섯 배 벌린다.
    for (sat, tolerance) in [(0.0, 1.0), (5.0, 3.0)] {
        let g = picture_with(&fx, &info, FxKind::AscCdl, &[(9, (sat * 1000.0) as i32)]);
        let l = luma(orange);
        let want = orange.map(|v| l + sat * (v - l));
        assert!(near(at(&g, 40, 90), want, tolerance), "sat {sat}: {:?}", at(&g, 40, 90));
    }

    // 비디오 리미터(100 IRE, 3 %, 스마트): 흰색의 휘도는 0.97 + 0.03·(1 − e⁻¹) = 0.989(252)로 눌리고, 회색은 그대로다.
    let white = fx.two_colours("white.mov", 0xFFFFFF, 0x808080);
    let g = picture_with(&fx, &white, FxKind::VideoLimiter, &[]);
    let knee = 0.97 + 0.03 * (1.0 - (-1.0f64).exp());
    assert!(near(at(&g, 40, 90), [knee; 3], 1.0), "limited {:?}", at(&g, 40, 90));
    assert!(near(at(&g, 280, 90), [128.0 / 255.0; 3], 1.0));
    // 색역 경고: 바뀐 흰색만 경고 색상(빨강)이 된다.
    let g = picture_with(&fx, &white, FxKind::VideoLimiter, &[(3, 1)]);
    assert!(near(at(&g, 40, 90), [1.0, 0.0, 0.0], 0.0) && near(at(&g, 280, 90), [128.0 / 255.0; 3], 1.0));

    // 색상 균형: 중간 톤 빨강 +100(+0.25 × 중간 톤 무게). 광도 유지면 휘도를 되돌린다.
    let l = luma(grey);
    let (ws, wh) = ((1.0 - l).powi(2), l * l);
    let wm = 1.0 - ws - wh;
    let g = picture_with(&fx, &info, FxKind::ColorBalance, &[(3, 1000)]);
    let want = [grey[0] + 0.25 * wm, grey[1], grey[2]];
    assert!(near(at(&g, 280, 90), want, 1.5), "balance {:?}", at(&g, 280, 90));
    let g = picture_with(&fx, &info, FxKind::ColorBalance, &[(3, 1000), (9, 1)]);
    let shift = -0.2126 * 0.25 * wm;
    let want = [want[0] + shift, want[1] + shift, want[2] + shift];
    assert!(near(at(&g, 280, 90), want, 1.5), "preserved {:?}", at(&g, 280, 90));

    // 3방향 색상 교정기: 밝은 영역 레벨 +20(+0.05 × 밝은 영역 무게). 어두운 회색은 거의 그대로다.
    let split = fx.two_colours("split.mov", 0xC8C8C8, 0x323232);
    let light = unit(at(&plain(&fx, &split), 40, 90));
    let l = luma(light);
    let t = ((l - 0.51) / 0.3).clamp(0.0, 1.0);
    let wh = t * t * (3.0 - 2.0 * t);
    let g = picture_with(&fx, &split, FxKind::ThreeWayColorCorrector, &[(8, 200)]);
    assert!(
        near(at(&g, 40, 90), light.map(|v| v + 0.05 * wh), 1.5),
        "three-way {:?}",
        at(&g, 40, 90)
    );
    assert!((at(&g, 280, 90)[1] as i32 - 50).abs() <= 1);
}

#[test]
fn colour_selections_keep_replace_and_turn_hues() {
    let fx = Fixture::new();
    // 왼쪽 빨강, 오른쪽 파랑.
    let info = fx.two_colours("rb.mov", 0xFF0000, 0x0000FF);
    let (red, blue) = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    // 색상 패스(빨강): 빨강은 남고, 파랑은 선형 빛 휘도의 회색(enc(0.0722) = 76)이 된다. 반전하면 거꾸로다.
    let g = picture_with(&fx, &info, FxKind::ColorPass, &[]);
    assert!(near(at(&g, 40, 90), red, 1.0) && near(at(&g, 280, 90), [enc(0.0722); 3], 2.0));
    let g = picture_with(&fx, &info, FxKind::ColorPass, &[(2, 1)]);
    assert!(near(at(&g, 40, 90), [enc(0.2126); 3], 2.0) && near(at(&g, 280, 90), blue, 1.0));
    // 색상 변경(빨강 → 파랑): 빨강의 색조만 돌린다. 파랑은 그대로다.
    let g = picture_with(&fx, &info, FxKind::ChangeToColor, &[]);
    assert!(
        near(at(&g, 40, 90), blue, 2.0) && near(at(&g, 280, 90), blue, 1.0),
        "{:?}",
        at(&g, 40, 90)
    );
    // 색상 유지(빨강, 양 100 %): 파랑은 선형 빛 휘도의 회색이 된다.
    let g = picture_with(&fx, &info, FxKind::LeaveColor, &[(0, 1000)]);
    assert!(near(at(&g, 40, 90), red, 1.0) && near(at(&g, 280, 90), [enc(0.0722); 3], 2.0));

    // 색상 바꾸기(빨강 → 파랑, 유사성 100 % = 1.2): 청록 쪽 회색(40, 128, 128)은 거리 1.10으로 부드러운 계단 안이라
    // 반쯤 파랑(HSL 밝기는 그대로)이 된다.
    let teal = fx.two_colours("teal.mov", 0x288080, 0xFF0000);
    let v = unit(at(&plain(&fx, &teal), 40, 90));
    let d = ((v[0] - 1.0).powi(2) + v[1].powi(2) + v[2].powi(2)).sqrt();
    let t = ((d - 1.02) / 0.18).clamp(0.0, 1.0);
    let k = 1.0 - t * t * (3.0 - 2.0 * t);
    let l = (v.iter().copied().fold(0.0, f64::max) + v.iter().copied().fold(1.0, f64::min)) / 2.0;
    let target = [0.0, 0.0, 2.0 * l];
    let want = [0, 1, 2].map(|i| v[i] + (target[i] - v[i]) * k);
    let g = picture_with(&fx, &teal, FxKind::ColorReplace, &[(0, 1000)]);
    assert!(
        near(at(&g, 40, 90), want, 3.0),
        "replaced {:?} (want {want:?})",
        at(&g, 40, 90)
    );
    assert!(
        near(at(&g, 280, 90), blue, 2.0),
        "the target itself {:?}",
        at(&g, 280, 90)
    );
    // 단색이면 바꿀 색 그대로다.
    let g = picture_with(&fx, &teal, FxKind::ColorReplace, &[(0, 1000), (1, 1), (3, 0x00FF00)]);
    let want = [0, 1, 2].map(|i| v[i] + ([0.0, 1.0, 0.0][i] - v[i]) * k);
    assert!(near(at(&g, 40, 90), want, 3.0), "solid {:?}", at(&g, 40, 90));

    // 채널 혼합: 빨강 ← 초록, 상수(빨강 +0.5, 초록 −0.2), 단색.
    let orange = fx.two_colours("orange.mov", 0xC86432, 0x808080);
    let o = unit(at(&plain(&fx, &orange), 40, 90));
    let g = picture_with(&fx, &orange, FxKind::ChannelMix, &[(0, 0), (1, 1000)]);
    assert!(near(at(&g, 40, 90), [o[1], o[1], o[2]], 1.0), "{:?}", at(&g, 40, 90));
    let g = picture_with(&fx, &orange, FxKind::ChannelMix, &[(3, 500), (7, -200)]);
    assert!(
        near(at(&g, 40, 90), [o[0] + 0.5, o[1] - 0.2, o[2]], 1.0),
        "{:?}",
        at(&g, 40, 90)
    );
    let g = picture_with(&fx, &orange, FxKind::ChannelMix, &[(12, 1)]);
    assert!(near(at(&g, 40, 90), [o[0]; 3], 1.0));
}

#[test]
fn keying_utilities_set_the_alpha() {
    let fx = Fixture::new();
    let split = fx.two_colours("split.mov", 0xC8C8C8, 0x808080);
    // 알파 조정: 불투명도 50 %는 검은 바탕에 반, 마스크만이면 그 알파(0.5)의 회색이 불투명하게 보인다.
    let g = picture_with(&fx, &split, FxKind::AlphaAdjust, &[(0, 500)]);
    assert!((at(&g, 40, 90)[1] as i32 - 100).abs() <= 1);
    let g = picture_with(&fx, &split, FxKind::AlphaAdjust, &[(0, 500), (3, 1)]);
    assert!(near(at(&g, 40, 90), [0.5; 3], 1.0) && near(at(&g, 280, 90), [0.5; 3], 1.0));
    // 알파 반전: 불투명한 그림이 다 투명해진다.
    let g = picture_with(&fx, &split, FxKind::AlphaAdjust, &[(2, 1)]);
    assert!(near(at(&g, 40, 90), [0.0; 3], 0.0));

    // 로고 잘라내기(흰 배경): 흰색은 투명해지고(검은 바탕), 분홍(255, 200, 200)은 배경 위에 얹었던 색을 되돌린
    // 빨강이다. 번짐 제거를 끄면 분홍 그대로, 검정 배경이면 분홍이 다 불투명하다.
    let logo = fx.two_colours("logo.mov", 0xFFFFFF, 0xFFC8C8);
    let pink = unit(at(&plain(&fx, &logo), 280, 90));
    let g = picture_with(&fx, &logo, FxKind::LogoCutout, &[]);
    assert!(near(at(&g, 40, 90), [0.0; 3], 0.0), "background {:?}", at(&g, 40, 90));
    assert!(
        near(at(&g, 280, 90), [1.0, 0.0, 0.0], 1.0 + X86_SLACK),
        "unmultiplied {:?}",
        at(&g, 280, 90)
    );
    let g = picture_with(&fx, &logo, FxKind::LogoCutout, &[(4, 0)]);
    assert!(near(at(&g, 280, 90), pink, 1.0));
    // 부드러움 100 %: 알파 = (0.216 − 0.05) / 0.95 = 0.17.
    let a0 = 1.0 - pink[1];
    let a = (a0 - 0.05) / 0.95;
    let g = picture_with(&fx, &logo, FxKind::LogoCutout, &[(3, 1000), (4, 0)]);
    assert!(
        near(at(&g, 280, 90), pink.map(|v| v * a), 1.5 + X86_SLACK),
        "soft {:?}",
        at(&g, 280, 90)
    );
    let g = picture_with(&fx, &logo, FxKind::LogoCutout, &[(0, 1)]);
    assert!(near(at(&g, 40, 90), [1.0; 3], 0.0) && near(at(&g, 280, 90), pink, 1.0 + X86_SLACK));
}

#[test]
fn stylize_effects_measure_linear_light_differences() {
    let fx = Fixture::new();
    let split = fx.two_colours("split.mov", 0xC8C8C8, 0x323232);
    let dry = plain(&fx, &split);
    let (light, dark) = (unit(at(&dry, 40, 90))[1], unit(at(&dry, 280, 90))[1]);
    let (ll, ld) = (dec(light), dec(dark));

    // 가장자리 찾기: 평평한 곳은 흰색, 경계 두 픽셀은 검정이다. 반전하면 거꾸로다.
    let g = picture_with(&fx, &split, FxKind::FindEdges, &[]);
    assert!(near(at(&g, 100, 90), [1.0; 3], 0.0) && near(at(&g, 159, 90), [0.0; 3], 0.0));
    assert!(near(at(&g, 160, 90), [0.0; 3], 0.0) && near(at(&g, 250, 90), [1.0; 3], 0.0));
    let g = picture_with(&fx, &split, FxKind::FindEdges, &[(0, 1)]);
    assert!(near(at(&g, 100, 90), [0.0; 3], 0.0) && near(at(&g, 159, 90), [1.0; 3], 0.0));
    // 원본과 30 % 혼합: 선형 빛으로 섞는다(밝은 평평한 곳 0.7 + 0.3·dec(200)).
    let g = picture_with(&fx, &split, FxKind::FindEdges, &[(1, 300)]);
    for (x, m, o) in [(100, 1.0, ll), (159, 0.0, ll), (250, 1.0, ld)] {
        let want = enc(0.7 * m + 0.3 * o);
        assert!(
            near(at(&g, x, 90), [want; 3], 2.0),
            "x {x}: {:?} (want {want})",
            at(&g, x, 90)
        );
    }

    // 색상 엠보스(0°, 부조 1, 대비 50): 경계 왼쪽은 오른쪽 이웃(어둡다)과 왼쪽 이웃의 선형 휘도 차만큼 어두워진다.
    let g = picture_with(&fx, &split, FxKind::ColorEmboss, &[(0, 0), (2, 500)]);
    let want = light + (ld - ll);
    assert!(
        near(at(&g, 159, 90), [want; 3], 2.0),
        "emboss {:?} (want {want})",
        at(&g, 159, 90)
    );
    assert!(near(at(&g, 100, 90), [light; 3], 1.0) && near(at(&g, 250, 90), [dark; 3], 1.0));
    // 180°면 거꾸로 밝아진다(잘려 흰색).
    let g = picture_with(&fx, &split, FxKind::ColorEmboss, &[(0, 1800), (2, 500)]);
    assert!(
        near(at(&g, 160, 90), [(dark + (ll - ld)).min(1.0); 3], 2.0),
        "{:?}",
        at(&g, 160, 90)
    );

    // 엠보스(0°, 부조 1.8, 대비 20): 평평한 곳은 가운데 회색(0.5), 경계 옆은 쌍선형으로 읽은 휘도 차 × 0.4만큼.
    let g = picture_with(&fx, &split, FxKind::Emboss, &[(0, 0), (2, 200)]);
    assert!(near(at(&g, 100, 90), [0.5; 3], 1.0) && near(at(&g, 250, 90), [0.5; 3], 1.0));
    // x 158: 159.8(159와 160 사이 0.8)과 156.2(밝다).
    let ahead = ll + (ld - ll) * 0.8;
    let want = 0.5 + (ahead - ll) * 0.4;
    assert!(
        near(at(&g, 158, 90), [want; 3], 2.0),
        "x 158 {:?} (want {want})",
        at(&g, 158, 90)
    );
    let want = 0.5 + (ld - ll) * 0.4;
    assert!(
        near(at(&g, 159, 90), [want; 3], 2.0),
        "x 159 {:?} (want {want})",
        at(&g, 159, 90)
    );
    // 원본과 100 % 혼합이면 그대로다.
    let g = picture_with(&fx, &split, FxKind::Emboss, &[(3, 1000)]);
    assert_eq!(g, dry);
}

#[test]
fn cineon_converter_and_median() {
    let fx = Fixture::new();
    let info = fx.two_colours("grey.mov", 0x808080, 0x404040);
    let v = unit(at(&plain(&fx, &info), 40, 90))[1];
    let k = 0.002 / 0.6;
    let off = 10f64.powf((95.0 - 685.0) * k);
    // 로그에서 선형으로(기본값): 롤오프 아래라 그대로다.
    let lin = ((10f64.powf((v * 1023.0 - 685.0) * k) - off) / (1.0 - off)).max(0.0);
    let g = picture_with(&fx, &info, FxKind::CineonConverter, &[]);
    assert!(
        near(at(&g, 40, 90), [lin.powf(1.0 / 1.7); 3], 1.0),
        "log to lin {:?}",
        at(&g, 40, 90)
    );
    // 선형에서 로그로.
    let code = 685.0 + (v.powf(1.7) * (1.0 - off) + off).log10() / k;
    let g = picture_with(&fx, &info, FxKind::CineonConverter, &[(0, 1)]);
    assert!(
        near(at(&g, 40, 90), [code / 1023.0; 3], 1.0),
        "lin to log {:?}",
        at(&g, 40, 90)
    );
    // 로그에서 로그로, 10비트 검정 점 80.
    let g = picture_with(&fx, &info, FxKind::CineonConverter, &[(0, 2), (1, 80)]);
    let want = ((v * 1023.0 - 80.0) / 605.0 * 590.0 + 95.0) / 1023.0;
    assert!(near(at(&g, 40, 90), [want; 3], 1.0), "log to log {:?}", at(&g, 40, 90));

    // 중앙값(반경 1): 한 픽셀 폭의 흰 선이 사라진다.
    let line = fx.picture(
        "line.mov",
        "color=c=black:s=320x180:r=30,drawbox=x=100:y=0:w=1:h=180:color=white:t=fill",
    );
    assert!(at(&plain(&fx, &line), 100, 90)[1] > 250);
    let g = picture_with(&fx, &line, FxKind::Median, &[(0, 1)]);
    assert!(at(&g, 100, 90)[1] < 5, "{:?}", at(&g, 100, 90));
}

#[test]
fn legacy_effects_behave_like_their_current_versions() {
    let fx = Fixture::new();
    let split = fx.two_colours("split.mov", 0xC8C8C8, 0x323232);
    // 방향 흐림(레거시)은 방향 흐림과 같은 그림이다.
    let values = [(0, 900), (1, 200)];
    assert_eq!(
        picture_with(&fx, &split, FxKind::DirectionalBlurLegacy, &values),
        picture_with(&fx, &split, FxKind::DirectionalBlur, &values)
    );
    // 가우시안 흐림(레거시)은 가장자리 픽셀을 반복하지 않아 가장자리가 투명하게 번진다.
    let g = picture_with(&fx, &split, FxKind::GaussianBlurLegacy, &[(0, 200)]);
    assert!(at(&g, 0, 90)[1] < 150 && (80..170).contains(&at(&g, 158, 90)[1]));
    // 모자이크(레거시) 가로 1블록: 한 줄이 모두 같은 색이다.
    let g = picture_with(&fx, &split, FxKind::MosaicLegacy, &[(0, 1)]);
    assert_eq!(at(&g, 10, 90), at(&g, 310, 90));
    // 노이즈(레거시) 100 %: 고르던 밝은 곳이 들쭉날쭉해진다(그레인 1픽셀).
    let g = picture_with(&fx, &split, FxKind::NoiseLegacy, &[(0, 1000)]);
    let row: Vec<u8> = (20..140).map(|x| at(&g, x, 90)[1]).collect();
    let (lo, hi) = (row.iter().min().unwrap(), row.iter().max().unwrap());
    assert!(hi - lo > 100, "noise spread {lo}–{hi}");
}
