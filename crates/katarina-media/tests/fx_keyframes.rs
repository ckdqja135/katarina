//! 효과 매개변수의 키프레임을 실제 FFmpeg로 그려, 프레임마다 그 시각의 값으로 고정한 효과와 같은 그림·소리가
//! 나오는지 잰다.

use std::path::PathBuf;
use std::process::Command;

use katarina_core::keyframe::Interp;
use katarina_core::keyframe_edit::{KeyRef, KeyTarget};
use katarina_core::{EditCommand, Fx, FxKind, MediaInfo, Project, RenderPlan, SeqFrame};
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

    /// 무늬가 있는 2초 그림(320×180, 30fps)과 0.5 직류 소리.
    fn clip(&self) -> MediaInfo {
        let out: PathBuf = self.dir.path().join("무늬.mov");
        kit::run(
            Command::new(&self.tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y"])
                .args(["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=2"])
                .args(["-f", "lavfi", "-i", "aevalsrc=0.5|0.5:s=48000:d=2"])
                .args([
                    "-c:v",
                    "libx264",
                    "-qp",
                    "0",
                    "-pix_fmt",
                    "yuv444p",
                    "-c:a",
                    "pcm_s16le",
                ])
                .arg(&out),
        );
        probe(&self.tools, &out).unwrap()
    }

    /// 1 kHz 사인(크기 0.25, 두 채널)의 3초 소리와 회색 그림.
    fn tone(&self) -> MediaInfo {
        let out: PathBuf = self.dir.path().join("사인.mov");
        kit::run(
            Command::new(&self.tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y"])
                .args(["-f", "lavfi", "-i", "color=c=gray:s=64x36:r=30:d=3"])
                .args([
                    "-f",
                    "lavfi",
                    "-i",
                    "aevalsrc='0.25*sin(2*PI*1000*t)|0.25*sin(2*PI*1000*t)':s=48000:d=3",
                ])
                .args(["-c:v", "libx264", "-c:a", "pcm_f32le"])
                .arg(&out),
        );
        probe(&self.tools, &out).unwrap()
    }
}

/// 키프레임을 켜기 전에 고정 값을 바꾼다.
fn set(project: &mut Project, clip: katarina_core::ClipId, param: usize, value: i32) {
    let mut values = effect(project, clip).values;
    values[param] = value;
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

/// 계획의 소리(48 kHz 스테레오 인터리브, 처음부터).
fn sound(fixture: &Fixture, plan: &RenderPlan) -> Vec<f32> {
    kit::f32_samples(&kit::run(
        &mut audio_command(&fixture.tools, plan, SeqFrame(0), 48_000).unwrap(),
    ))
}

/// `channel`(0 왼쪽, 1 오른쪽)의 `at`초 앞뒤 10 ms의 실효값(dB).
fn level(sound: &[f32], channel: usize, at: f64) -> f64 {
    let (a, b) = (((at - 0.01) * 48_000.0) as usize, ((at + 0.01) * 48_000.0) as usize);
    let sum: f64 = (a..b).map(|i| f64::from(sound[2 * i + channel]).powi(2)).sum();
    10.0 * (sum / (b - a) as f64).max(1e-12).log10()
}

/// 키프레임을 건 오디오 효과의 `seconds` 자리 레벨이 그 시각의 값으로 고정한 효과의 레벨과 `tolerance` dB 안에서
/// 같다.
fn sounds_like(
    fixture: &Fixture,
    info: &MediaInfo,
    project: &Project,
    clip: katarina_core::ClipId,
    seconds: &[f64],
    tolerance: f64,
) {
    let keyed = sound(fixture, &project.render_plan().unwrap());
    for &at in seconds {
        let fixed = sound(fixture, &frozen(info, project, clip, (at * 30.0).round() as i64));
        for channel in 0..2 {
            let (got, want) = (level(&keyed, channel, at), level(&fixed, channel, at));
            assert!(
                (got - want).abs() <= tolerance,
                "{:?} at {at}s channel {channel}: {got:.2} dB, frozen {want:.2} dB",
                effect(project, clip).kind
            );
        }
    }
}

/// 첫 클립(효과 종류에 맞는 트랙)에 효과 하나를 건 프로젝트와 그 클립.
fn project_with(info: &MediaInfo, kind: FxKind) -> (Project, katarina_core::ClipId) {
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
    (project, clip)
}

/// 매개변수 `param`에 (시퀀스 프레임, 값) 키프레임들을 찍는다(효과 컨트롤과 같은 명령).
fn keys(project: &mut Project, clip: katarina_core::ClipId, param: usize, at: &[(i64, i32)]) {
    project
        .apply(EditCommand::ToggleFxAnimation {
            clip,
            index: 0,
            param,
            at: SeqFrame(at[0].0),
        })
        .unwrap();
    for &(frame, value) in at {
        // 효과 컨트롤처럼 그 시각의 값들을 보낸다.
        let seq = project.sequence().unwrap();
        let c = seq.clip(clip).unwrap().1;
        let mut values = c.fx[0].at(c.key_time(SeqFrame(frame), seq.frame_rate())).values;
        values[param] = value;
        let _ = project.apply(EditCommand::SetFx {
            clip,
            index: 0,
            values,
            reset: false,
            at: SeqFrame(frame),
        });
    }
}

fn effect(project: &Project, clip: katarina_core::ClipId) -> Fx {
    project.sequence().unwrap().clip(clip).unwrap().1.fx[0].clone()
}

/// 시퀀스 프레임 `frame`의 효과를 그 시각의 값으로 고정한 계획.
fn frozen(info: &MediaInfo, keyed: &Project, clip: katarina_core::ClipId, frame: i64) -> RenderPlan {
    let seq = keyed.sequence().unwrap();
    let c = seq.clip(clip).unwrap().1;
    let fx = c.fx[0].at(c.key_time(SeqFrame(frame), seq.frame_rate()));
    let (mut project, id) = project_with(info, fx.kind);
    project
        .apply(EditCommand::SetFx {
            clip: id,
            index: 0,
            values: fx.values,
            reset: false,
            at: SeqFrame(0),
        })
        .ok();
    project.render_plan().unwrap()
}

/// 계획의 `frame`번째 프레임(320×180)의 RGBA.
fn picture(fx: &Fixture, plan: &RenderPlan, frame: i64) -> Vec<[u8; 4]> {
    let segment = plan.frame_at(SeqFrame(frame)).unwrap();
    let raw = kit::run(&mut video_command(&fx.tools, plan, &[segment], (320, 180)).unwrap());
    raw.as_chunks::<4>().0[..320 * 180].to_vec()
}

/// 두 그림의 가장 큰 채널 차이.
fn worst(a: &[[u8; 4]], b: &[[u8; 4]]) -> u8 {
    a.iter()
        .zip(b)
        .flat_map(|(p, q)| (0..4).map(move |i| p[i].abs_diff(q[i])))
        .max()
        .unwrap()
}

/// 키프레임을 건 효과의 프레임들이 그 시각의 값으로 고정한 효과와 같다.
fn follows(
    fixture: &Fixture,
    info: &MediaInfo,
    project: &Project,
    clip: katarina_core::ClipId,
    frames: &[i64],
    tolerance: u8,
) {
    let plan = project.render_plan().unwrap();
    for &frame in frames {
        let keyed = picture(fixture, &plan, frame);
        let fixed = picture(fixture, &frozen(info, project, clip, frame), frame);
        let d = worst(&keyed, &fixed);
        assert!(
            d <= tolerance,
            "{:?} frame {frame}: differs by {d}",
            effect(project, clip).kind
        );
    }
}

#[test]
fn blur_follows_its_keyframes_frame_by_frame() {
    let fixture = Fixture::new();
    let info = fixture.clip();
    let (mut project, clip) = project_with(&info, FxKind::GaussianBlur);
    keys(&mut project, clip, 0, &[(0, 0), (30, 200)]);
    assert_eq!(effect(&project, clip).keys[&0].len(), 2);
    // 0번째 프레임은 흐림 0이라 정지 효과가 아예 빠진다(효과를 거치지 않는 그림과는 색 변환 경로가 다르다).
    // 투명한 여백이 가장 큰 흐림에 맞춰 넓어서 가장자리가 2까지 다르다(안쪽은 같다).
    follows(&fixture, &info, &project, clip, &[1, 12, 29, 30, 50], 2);
    // 처음은 거의 흐리지 않고, 끝은 많이 흐리다.
    let plan = project.render_plan().unwrap();
    assert!(worst(&picture(&fixture, &plan, 1), &picture(&fixture, &plan, 45)) > 40);
}

#[test]
fn brightness_holds_and_tint_eases_between_keyframes() {
    let fixture = Fixture::new();
    let info = fixture.clip();
    let (mut project, clip) = project_with(&info, FxKind::BrightnessContrast);
    keys(&mut project, clip, 0, &[(5, -300), (20, 400)]);
    keys(&mut project, clip, 1, &[(10, 0), (40, 600)]);
    // 밝기의 첫 키프레임을 홀드로: 20번째 프레임 전까지 −30.
    let seq = project.sequence().unwrap();
    let c = seq.clip(clip).unwrap().1;
    let (at, t19) = (
        c.key_time(SeqFrame(5), seq.frame_rate()),
        c.key_time(SeqFrame(19), seq.frame_rate()),
    );
    project
        .apply(EditCommand::SetInterpolation {
            keys: vec![KeyRef {
                clip,
                target: KeyTarget::Fx { index: 0, param: 0 },
                at,
            }],
            interp: Interp::Hold,
        })
        .unwrap();
    assert_eq!(effect(&project, clip).value_at(0, t19), -300);
    follows(&fixture, &info, &project, clip, &[0, 5, 19, 20, 25, 40], 1);

    let (mut project, clip) = project_with(&info, FxKind::Tint);
    keys(&mut project, clip, 2, &[(0, 0), (30, 1000)]);
    keys(&mut project, clip, 1, &[(0, 0xFF_FFFF), (30, 0xFF_8000)]);
    let seq = project.sequence().unwrap();
    let c = seq.clip(clip).unwrap().1;
    let at = c.key_time(SeqFrame(0), seq.frame_rate());
    project
        .apply(EditCommand::SetInterpolation {
            keys: vec![KeyRef {
                clip,
                target: KeyTarget::Fx { index: 0, param: 2 },
                at,
            }],
            interp: Interp::Bezier,
        })
        .unwrap();
    follows(&fixture, &info, &project, clip, &[0, 7, 15, 30], 1);
}

#[test]
fn amplify_and_mute_follow_their_keyframes() {
    let fixture = Fixture::new();
    let info = fixture.clip();
    let (mut project, clip) = project_with(&info, FxKind::Amplify);
    // −20 dB에서 1초 동안 0 dB로.
    keys(&mut project, clip, 0, &[(0, -200), (30, 0)]);
    let plan = project.render_plan().unwrap();
    let sound = kit::f32_samples(&kit::run(
        &mut audio_command(&fixture.tools, &plan, SeqFrame(0), 48_000).unwrap(),
    ));
    let db_at = |seconds: f64| {
        let i = (seconds * 48_000.0) as usize;
        20.0 * f64::from(sound[2 * i].abs() / 0.5).log10()
    };
    // 값은 256샘플마다 바뀐다(FilmCraft와 같다): 그 사이에 0.11 dB까지 늦다.
    for (seconds, want) in [(0.1, -18.0), (0.5, -10.0), (0.9, -2.0), (1.5, 0.0)] {
        let got = db_at(seconds);
        assert!((got - want).abs() < 0.12, "{seconds}s: {got:.2} dB, want {want}");
    }
    // 중간부터 읽어도(재생 위치) 같은 값이다.
    let late = kit::f32_samples(&kit::run(
        &mut audio_command(&fixture.tools, &plan, SeqFrame(15), 48_000).unwrap(),
    ));
    let got = 20.0 * f64::from(late[2 * 2400].abs() / 0.5).log10();
    assert!((got - db_at(0.55)).abs() < 0.12, "late start: {got:.2} dB");

    // 음소거는 확인란이라 키프레임 사이에서 앞 값을 지킨다: 1초부터 소리가 없다.
    let (mut project, clip) = project_with(&info, FxKind::Mute);
    keys(&mut project, clip, 0, &[(0, 0), (30, 1)]);
    let plan = project.render_plan().unwrap();
    let sound = kit::f32_samples(&kit::run(
        &mut audio_command(&fixture.tools, &plan, SeqFrame(0), 48_000).unwrap(),
    ));
    assert!((sound[2 * 24_000] - 0.5).abs() < 1e-3, "before the key it plays");
    assert!(sound[2 * 50_000].abs() < 1e-6, "after the key it is muted");
}

#[test]
fn mosaic_procamp_and_levels_follow_their_keyframes() {
    let fixture = Fixture::new();
    let info = fixture.clip();
    // 모자이크: 블록 수와 부드러움.
    let (mut project, clip) = project_with(&info, FxKind::Mosaic);
    keys(&mut project, clip, 0, &[(0, 8), (30, 64)]);
    keys(&mut project, clip, 3, &[(0, 0), (30, 1000)]);
    follows(&fixture, &info, &project, clip, &[0, 10, 20, 30, 45], 1);
    let (mut project, clip) = project_with(&info, FxKind::MosaicLegacy);
    keys(&mut project, clip, 0, &[(0, 4), (20, 40)]);
    keys(&mut project, clip, 1, &[(0, 40), (20, 4)]);
    follows(&fixture, &info, &project, clip, &[0, 7, 20], 1);

    // ProcAmp: 밝기와 대비.
    let (mut project, clip) = project_with(&info, FxKind::ProcAmp);
    keys(&mut project, clip, 0, &[(0, -500), (30, 500)]);
    keys(&mut project, clip, 1, &[(0, 500), (30, 1500)]);
    follows(&fixture, &info, &project, clip, &[0, 10, 15, 30], 1);
    // 색조를 돌리면 정지 효과는 밝기·대비까지 한 LUT에 굽는다: 값이 잘리는 곳 둘레가 조금 다르다.
    let (mut project, clip) = project_with(&info, FxKind::ProcAmp);
    set(&mut project, clip, 2, 900);
    keys(&mut project, clip, 0, &[(0, -200), (30, 200)]);
    follows(&fixture, &info, &project, clip, &[0, 15, 30], 6);

    // 레벨: 입력 검정과 출력 흰색.
    let (mut project, clip) = project_with(&info, FxKind::Levels);
    keys(&mut project, clip, 0, &[(0, 0), (30, 80)]);
    keys(&mut project, clip, 3, &[(0, 255), (30, 128)]);
    follows(&fixture, &info, &project, clip, &[10, 20, 30], 1);
    // 감마가 있으면 정지 효과의 식 그대로 표를 다시 만든다.
    let (mut project, clip) = project_with(&info, FxKind::Levels);
    set(&mut project, clip, 4, 180);
    keys(&mut project, clip, 1, &[(0, 255), (30, 150)]);
    follows(&fixture, &info, &project, clip, &[0, 15, 30], 0);
}

#[test]
fn equaliser_channel_gains_and_dynamics_follow_their_keyframes() {
    let fixture = Fixture::new();
    let info = fixture.tone();
    // 그래픽 EQ의 1 kHz 밴드를 +12 dB에서 −12 dB로, 마스터 게인은 그대로.
    let (mut project, clip) = project_with(&info, FxKind::GraphicEq10);
    set(&mut project, clip, 3, 60);
    keys(&mut project, clip, 5, &[(0, 120), (60, -120)]);
    sounds_like(&fixture, &info, &project, clip, &[0.5, 1.0, 1.5, 2.5], 0.3);
    let plain = level(&sound(&fixture, &project.render_plan().unwrap()), 0, 1.0);
    assert!(
        (plain - (-15.05)).abs() < 0.3,
        "at 0 dB the tone is as it was: {plain:.2} dB"
    );

    // 채널 볼륨: 왼쪽만 −20 dB에서 0 dB로.
    let (mut project, clip) = project_with(&info, FxKind::ChannelVolume);
    set(&mut project, clip, 1, -60);
    keys(&mut project, clip, 0, &[(0, -200), (30, 0)]);
    sounds_like(&fixture, &info, &project, clip, &[0.2, 0.5, 0.8, 1.5], 0.3);
    let got = sound(&fixture, &project.render_plan().unwrap());
    assert!((level(&got, 0, 1.5) - (-15.05)).abs() < 0.1);
    assert!((level(&got, 1, 1.5) - (-21.05)).abs() < 0.1);

    // 밸런스: 오른쪽 끝에서 왼쪽 끝으로.
    let (mut project, clip) = project_with(&info, FxKind::Balance);
    keys(&mut project, clip, 0, &[(0, 800), (60, -800)]);
    sounds_like(&fixture, &info, &project, clip, &[0.3, 1.0, 1.7], 0.3);

    // 볼륨 효과.
    let (mut project, clip) = project_with(&info, FxKind::Volume);
    keys(&mut project, clip, 1, &[(0, -300), (30, 60)]);
    sounds_like(&fixture, &info, &project, clip, &[0.5, 1.5], 0.3);

    // 압축기: 임계값이 1초에 −40 dB에서 0 dB로 바뀐다(홀드). 앞은 눌리고, 뒤는 그대로다.
    let (mut project, clip) = project_with(&info, FxKind::SingleBandCompressor);
    keys(&mut project, clip, 0, &[(0, -400), (30, 0)]);
    let seq = project.sequence().unwrap();
    let c = seq.clip(clip).unwrap().1;
    let at = c.key_time(SeqFrame(0), seq.frame_rate());
    project
        .apply(EditCommand::SetInterpolation {
            keys: vec![KeyRef {
                clip,
                target: KeyTarget::Fx { index: 0, param: 0 },
                at,
            }],
            interp: Interp::Hold,
        })
        .unwrap();
    sounds_like(&fixture, &info, &project, clip, &[0.8, 2.5], 0.5);
    let got = sound(&fixture, &project.render_plan().unwrap());
    assert!(level(&got, 0, 0.8) < -25.0, "compressed: {:.2} dB", level(&got, 0, 0.8));
    assert!(
        (level(&got, 0, 2.5) - (-15.05)).abs() < 0.3,
        "released: {:.2} dB",
        level(&got, 0, 2.5)
    );

    // 하드 리미터: 최대 진폭이 0 dB에서 −24 dB로(홀드).
    let (mut project, clip) = project_with(&info, FxKind::HardLimiter);
    keys(&mut project, clip, 0, &[(0, 0), (30, -240)]);
    let seq = project.sequence().unwrap();
    let c = seq.clip(clip).unwrap().1;
    let at = c.key_time(SeqFrame(0), seq.frame_rate());
    project
        .apply(EditCommand::SetInterpolation {
            keys: vec![KeyRef {
                clip,
                target: KeyTarget::Fx { index: 0, param: 0 },
                at,
            }],
            interp: Interp::Hold,
        })
        .unwrap();
    sounds_like(&fixture, &info, &project, clip, &[0.5, 2.5], 0.5);
}

#[test]
fn invert_gamma_and_equalisers_follow_their_keyframes() {
    let fixture = Fixture::new();
    let info = fixture.clip();
    // 반전: 원래 그림과 섞기 0 %에서 100 %로.
    let (mut project, clip) = project_with(&info, FxKind::Invert);
    keys(&mut project, clip, 1, &[(0, 0), (30, 1000)]);
    follows(&fixture, &info, &project, clip, &[0, 10, 29], 1);
    // 감마 보정.
    let (mut project, clip) = project_with(&info, FxKind::GammaCorrection);
    keys(&mut project, clip, 0, &[(0, 50), (30, 200)]);
    follows(&fixture, &info, &project, clip, &[0, 10, 30], 0);

    let info = fixture.tone();
    // 그래픽 EQ(20밴드)의 1 kHz 밴드.
    let (mut project, clip) = project_with(&info, FxKind::GraphicEq20);
    let band = band_1k(FxKind::GraphicEq20);
    keys(&mut project, clip, band, &[(0, 120), (60, -120)]);
    sounds_like(&fixture, &info, &project, clip, &[0.5, 1.0, 1.5, 2.5], 0.3);
    // 파라메트릭 EQ: 피킹 밴드 하나의 주파수를 1 kHz로 옮기며 게인을 키운다, 하이 패스 주파수도 움직인다.
    let (mut project, clip) = project_with(&info, FxKind::ParametricEq);
    set(&mut project, clip, 1, 1);
    keys(&mut project, clip, 2, &[(0, 30), (60, 600)]);
    keys(&mut project, clip, 9, &[(0, 300), (60, 1000)]);
    keys(&mut project, clip, 10, &[(0, 0), (60, 120)]);
    sounds_like(&fixture, &info, &project, clip, &[0.5, 1.0, 1.5, 2.5], 0.3);
}

/// 그래픽 EQ에서 1 kHz 밴드의 자리.
fn band_1k(kind: FxKind) -> usize {
    kind.params()
        .iter()
        .position(|p| p.name.starts_with("1 kHz") || p.name.starts_with("1000"))
        .unwrap_or_else(|| {
            panic!(
                "no 1 kHz band in {:?}: {:?}",
                kind,
                kind.params().iter().map(|p| p.name).collect::<Vec<_>>()
            )
        })
}

/// 두 그림의 평균 채널 차이.
fn mean(a: &[[u8; 4]], b: &[[u8; 4]]) -> f64 {
    let sum: u64 = a
        .iter()
        .zip(b)
        .flat_map(|(p, q)| (0..3).map(move |i| u64::from(p[i].abs_diff(q[i]))))
        .sum();
    sum as f64 / (a.len() * 3) as f64
}

/// 조정 레이어에 건 효과의 키프레임은 그 레이어의 시간을 따른다: 시퀀스 10번째 장에 놓은 "흐림 인" 조정 레이어는
/// 레이어의 처음 1초 동안 풀린다. 가운데부터 이어 읽어도 한 장씩 읽은 것과 같다.
#[test]
fn keyframes_on_an_adjustment_layer_follow_the_layer_time() {
    let fixture = Fixture::new();
    let info = fixture.clip();
    let mut plain = Project::new();
    plain.load_media(info);
    let mut project = plain.clone();
    let preset = katarina_core::effect_preset::builtin_presets()
        .into_iter()
        .find(|p| p.name == "흐림 인")
        .unwrap();
    let v2 = project.sequence().unwrap().video_tracks()[1].id;
    project
        .apply(EditCommand::PresetLayer {
            preset: Box::new(preset),
            at: SeqFrame(10),
            frames: 45,
            track: katarina_core::PlaceTrack::Track(v2),
        })
        .unwrap();
    let (keyed, plain) = (project.render_plan().unwrap(), plain.render_plan().unwrap());
    let blur = |frame: i64| mean(&picture(&fixture, &keyed, frame), &picture(&fixture, &plain, frame));
    let (start, half, done) = (blur(10), blur(25), blur(45));
    // 다 풀린 뒤에 남는 차이는 조정 레이어가 늘 거치는 색 변환이다(고치기 전에는 셋 다 처음 값이었다).
    assert!(
        start > half && half > done && done < start / 10.0,
        "{start} {half} {done}"
    );
    // 가운데(20번째 장)부터 이어 읽은 25번째 장도 같다(레이어 시각 10장 = 0.333…초를 반올림하지 않으면 한 장 늦었다).
    let tail = keyed.tail_from(SeqFrame(20));
    let raw = kit::run(&mut video_command(&fixture.tools, &keyed, &tail[..1], (320, 180)).unwrap());
    let run: Vec<[u8; 4]> = raw.as_chunks::<4>().0[5 * 320 * 180..6 * 320 * 180].to_vec();
    assert_eq!(worst(&run, &picture(&fixture, &keyed, 25)), 0);
}

/// 사진에 건 효과의 키프레임도 장마다 그 시각의 값을 따른다: 흐림이 20에서 0으로 풀린다. 사진은 한 장뿐이라
/// 디코딩한 장에 바로 효과를 걸면 첫 시각의 값에 멈춘다.
#[test]
fn keyframes_on_a_photo_follow_the_clip_time() {
    let fixture = Fixture::new();
    let path = fixture.dir.path().join("무늬.png");
    kit::run(
        Command::new(&fixture.tools.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(["-f", "lavfi", "-i", "testsrc2=s=320x180:r=1:d=1", "-frames:v", "1"])
            .arg(&path),
    );
    let info = probe(&fixture.tools, &path).unwrap();
    let (mut project, clip) = project_with(&info, FxKind::GaussianBlur);
    keys(&mut project, clip, 0, &[(0, 200), (30, 0)]);
    // 흐림 0인 장은 정지 효과가 빠져 색 변환 경로가 달라서 고르지 않는다. 반올림으로 3까지 다르다(첫 값에 멈추면
    // 1번째 장부터 8 넘게 다르다).
    follows(&fixture, &info, &project, clip, &[1, 10, 20, 29], 3);
    let plan = project.render_plan().unwrap();
    assert!(worst(&picture(&fixture, &plan, 1), &picture(&fixture, &plan, 35)) > 40);
}
