//! 실제 FFmpeg로 소리 기능(채널 고르기, 클립 게인, 볼륨 바이패스·채널 볼륨·패너, 오디오 전환)을 표본 단위로
//! 잰다. 값은 FilmCraft(`crates/render/src/audio.rs`, `transitions.rs`)의 식과 맞춘다.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::AtomicBool;

use katarina_core::{
    ClipId, EditCommand, EffectEdit, Effects, GainMode, MediaInfo, Project, RenderPlan, SeqFrame, Tick, TransitionKind,
};
use katarina_media::decode::audio_command;
use katarina_media::peak::{PeakRange, source_peak};
use katarina_media::{FfmpegTools, PcmRequest, probe};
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

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// `aevalsrc` 식(채널마다 `|`로 나눈 것)과 채널 배치로 만든 48kHz 소리 파일(32비트 실수 WAV).
    fn sound(&self, name: &str, exprs: &str, layout: &str, seconds: u32) -> MediaInfo {
        let path = self.path(name);
        kit::run(
            Command::new(&self.tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
                .arg(format!("aevalsrc='{exprs}':s=48000:d={seconds}:c={layout}"))
                .args(["-c:a", "pcm_f32le"])
                .arg(&path),
        );
        probe(&self.tools, &path).unwrap()
    }

    /// 계획의 소리를 `from`부터 끝까지 48kHz 스테레오로(왼쪽, 오른쪽).
    fn audio(&self, plan: &RenderPlan, from: SeqFrame) -> (Vec<f32>, Vec<f32>) {
        let raw = kit::f32_samples(&kit::run(&mut audio_command(&self.tools, plan, from, 48_000).unwrap()));
        let pairs = raw.as_chunks::<2>().0;
        (
            pairs.iter().map(|p| p[0]).collect(),
            pairs.iter().map(|p| p[1]).collect(),
        )
    }
}

/// A1의 첫 클립.
fn audio_clip(project: &Project) -> ClipId {
    project.sequence().unwrap().audio_tracks()[0].clips()[0].id
}

/// `[from, to)`초에서 가장 큰 크기.
fn peak(samples: &[f32], from: f64, to: f64) -> f32 {
    let (a, b) = ((from * 48_000.0) as usize, (to * 48_000.0) as usize);
    samples[a..b].iter().fold(0.0f32, |m, v| m.max(v.abs()))
}

fn db(v: f32) -> f32 {
    20.0 * v.max(1e-12).log10()
}

fn set_effects(project: &mut Project, effects: Effects, edit: EffectEdit) {
    let clip = audio_clip(project);
    project
        .apply(EditCommand::SetEffects {
            clip,
            effects,
            edit,
            at: SeqFrame(0),
        })
        .unwrap();
}

#[test]
fn mono_plays_on_both_sides_at_unity_and_surround_folds_like_filmcraft() {
    let fx = Fixture::new();
    // −18.06 dBFS 모노 사인파는 두 쪽 모두 −18.06(전에는 aformat이 −3dB씩 나눠 −21.07이었다).
    let mut project = Project::new();
    project.load_media(fx.sound("mono.wav", "0.125*sin(2*PI*1000*t)", "mono", 2));
    let (l, r) = fx.audio(&project.render_plan().unwrap(), SeqFrame(0));
    for side in [&l, &r] {
        assert!(
            (db(peak(side, 0.5, 1.5)) + 18.06).abs() < 0.01,
            "{}",
            db(peak(side, 0.5, 1.5))
        );
    }

    // 5.1(L R C LFE Ls Rs): Lo = L + 0.7071·C + 0.7071·Ls, Ro = R + 0.7071·C + 0.7071·Rs, LFE는 버린다.
    project.load_media(fx.sound("surround.wav", "0.1|0.2|0.3|0.5|0.05|0.07", "5.1", 2));
    let (l, r) = fx.audio(&project.render_plan().unwrap(), SeqFrame(0));
    let k = std::f32::consts::FRAC_1_SQRT_2;
    assert!((l[48_000] - (0.1 + k * 0.3 + k * 0.05)).abs() < 1e-4, "{}", l[48_000]);
    assert!((r[48_000] - (0.2 + k * 0.3 + k * 0.07)).abs() < 1e-4, "{}", r[48_000]);

    // 4채널은 앞 두 채널만(나머지를 섞지 않는다).
    project.load_media(fx.sound("quad.wav", "0.1|0.2|0.4|0.4", "4.0", 2));
    let (l, r) = fx.audio(&project.render_plan().unwrap(), SeqFrame(0));
    assert!(
        (l[48_000] - 0.1).abs() < 1e-5 && (r[48_000] - 0.2).abs() < 1e-5,
        "{} {}",
        l[48_000],
        r[48_000]
    );
}

#[test]
fn clip_gain_multiplies_with_volume_and_keyframes() {
    let fx = Fixture::new();
    let mut project = Project::new();
    project.load_media(fx.sound("tone.wav", "0.25|0.25", "stereo", 2));
    let clip = audio_clip(&project);
    let level = |project: &Project| {
        let (l, r) = fx.audio(&project.render_plan().unwrap(), SeqFrame(0));
        (l[24_000], r[24_000], l[72_000])
    };
    // 게인 +6dB: 0.25 → 0.5. 볼륨 −6dB와 함께면 그대로.
    project
        .apply(EditCommand::AudioGain {
            clips: vec![clip],
            mode: GainMode::Set(60),
        })
        .unwrap();
    let (l, r, _) = level(&project);
    assert!((db(l) - db(0.25) - 6.0).abs() < 0.01 && (l - r).abs() < 1e-6, "{l} {r}");
    set_effects(
        &mut project,
        Effects {
            volume: -60,
            gain: 60,
            ..Default::default()
        },
        EffectEdit::Volume,
    );
    assert!((level(&project).0 - 0.25).abs() < 1e-4);
    // 볼륨 키프레임(0초 −6dB → 1초 0dB)에도 게인이 곱해진다.
    project
        .apply(EditCommand::ToggleAnimation {
            clip,
            property: katarina_core::Property::Volume,
            at: SeqFrame(0),
        })
        .unwrap();
    project.set_playhead(SeqFrame(30));
    set_effects(
        &mut project,
        Effects {
            volume: 0,
            gain: 60,
            ..Default::default()
        },
        EffectEdit::Volume,
    );
    let (_, _, late) = level(&project);
    assert!((db(late) - db(0.25) - 6.0).abs() < 0.01, "{late}");
    // 게인이 −96dB 이하면 볼륨과 상관없이 무음.
    project
        .apply(EditCommand::AudioGain {
            clips: vec![clip],
            mode: GainMode::Set(-960),
        })
        .unwrap();
    assert_eq!(level(&project), (0.0, 0.0, 0.0));
}

#[test]
fn peaks_are_measured_on_the_used_source_range_and_normalize_the_clip() {
    let fx = Fixture::new();
    // 0–1초 −18.06 dBFS, 1–2초 −6.02 dBFS 사인파(44.1kHz 원본을 48kHz로 잰다).
    let info = {
        let path = fx.path("steps.wav");
        kit::run(
            Command::new(&fx.tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
                .arg("aevalsrc='if(lt(t,1),0.125,0.5)*sin(2*PI*441*t)':s=44100:d=2")
                .args(["-c:a", "pcm_f32le"])
                .arg(&path),
        );
        probe(&fx.tools, &path).unwrap()
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let measure = |from: f64, seconds: f64| {
        let ticks = |s: f64| Tick((s * katarina_core::TICKS_PER_SECOND as f64) as i64);
        source_peak(
            &fx.tools,
            &PeakRange {
                path: info.path.clone(),
                stream: info.audio.as_ref().unwrap().index,
                start: ticks(from),
                length: ticks(seconds),
                sample_rate: 48_000,
            },
            &cancel,
        )
        .unwrap()
    };
    let quiet = measure(0.0, 0.9);
    assert!((quiet + 18.06).abs() < 0.05, "{quiet}");
    let loud = measure(1.1, 0.8);
    assert!((loud + 6.02).abs() < 0.05, "{loud}");

    // 최대 피크 정규화(−1dB): 잰 피크로 게인을 정하면 소리의 피크가 −1dB가 된다.
    let mut project = Project::new();
    let peak_db = measure(0.0, 2.0);
    project.load_media(info.clone());
    let clip = audio_clip(&project);
    project
        .apply(EditCommand::AudioGain {
            clips: vec![clip],
            mode: GainMode::NormalizeMax {
                target: -10,
                peaks: vec![(clip, (peak_db * 100.0).round() as i32)],
            },
        })
        .unwrap();
    let (l, _) = fx.audio(&project.render_plan().unwrap(), SeqFrame(0));
    let out = db(peak(&l, 1.1, 1.9));
    assert!((out + 1.0).abs() < 0.1, "{out}");
}

#[test]
fn extracted_audio_keeps_every_channel_as_16_bit_wav() {
    let fx = Fixture::new();
    let surround = fx.sound("surround.wav", "0.1|0.2|0.3|0.5|0.05|0.07", "5.1", 1);
    let out = fx.path("surround 오디오 추출.wav");
    let stream = surround.audio.as_ref().unwrap().index;
    let idle = AtomicBool::new(false);
    fx.tools.extract_audio(&surround.path, stream, &out, &idle).unwrap();
    let wav = probe(&fx.tools, &out).unwrap();
    let audio = wav.audio.unwrap();
    assert_eq!((audio.codec.as_str(), audio.channels), ("pcm_s16le", 6));
    // 이미 있는 파일은 덮어쓰지도 지우지도 않는다.
    let before = std::fs::read(&out).unwrap();
    assert!(fx.tools.extract_audio(&surround.path, stream, &out, &idle).is_err());
    assert_eq!(std::fs::read(&out).unwrap(), before);
    // 취소하면 쓰던 파일을 남기지 않는다.
    let cancelled = fx.path("취소된 추출.wav");
    let result = fx
        .tools
        .extract_audio(&surround.path, stream, &cancelled, &AtomicBool::new(true));
    assert_eq!(result, Err("cancelled".to_string()));
    assert!(!cancelled.exists());
}

#[test]
fn pcm_for_aaf_and_omf_is_the_asked_range_channel_and_depth() {
    let fx = Fixture::new();
    let tone = fx.sound("tone.wav", "0.25|-0.5", "stereo", 1);
    let stream = tone.audio.as_ref().unwrap().index;
    let idle = AtomicBool::new(false);
    let request = PcmRequest {
        sample_rate: 48_000,
        bits: 16,
        channels: 2,
        channel: None,
        start: 4_800,
        frames: 4_800,
    };
    let s16 = |b: &[u8]| -> Vec<i16> { b.chunks(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect() };
    let both = s16(&fx.tools.read_pcm(&tone.path, stream, &request, &idle).unwrap());
    assert_eq!(both.len(), 9_600);
    assert!(both.chunks(2).all(|f| f == [8_192, -16_384]), "{:?}", &both[..8]);
    // 한 채널만, 24비트.
    let right = PcmRequest {
        bits: 24,
        channel: Some(1),
        ..request
    };
    let pcm = fx.tools.read_pcm(&tone.path, stream, &right, &idle).unwrap();
    assert_eq!(pcm.len(), 4_800 * 3);
    assert!(pcm.chunks(3).all(|c| c == [0x00, 0x00, 0xC0]), "{:?}", &pcm[..6]);
    // 다른 샘플 레이트로 바꾸고, 원본 끝 뒤는 조용함으로 채운다.
    let past = PcmRequest {
        sample_rate: 44_100,
        start: 43_100,
        frames: 2_000,
        ..request
    };
    let tail = s16(&fx.tools.read_pcm(&tone.path, stream, &past, &idle).unwrap());
    assert_eq!(tail.len(), 4_000);
    assert!(
        tail[..1_800].chunks(2).all(|f| (f[0] - 8_192).abs() < 40),
        "{:?}",
        &tail[..8]
    );
    assert!(tail[2_200..].iter().all(|&v| v == 0));
    assert_eq!(
        fx.tools.read_pcm(&tone.path, stream, &request, &AtomicBool::new(true)),
        Err("cancelled".to_string())
    );
}

#[test]
fn levels_at_or_below_minus_96_db_are_silent() {
    let fx = Fixture::new();
    let mut project = Project::new();
    project.load_media(fx.sound("tone.wav", "0.5|0.5", "stereo", 2));
    for (volume, silent) in [(-960, true), (-2875, true), (-950, false)] {
        set_effects(
            &mut project,
            Effects {
                volume,
                ..Default::default()
            },
            EffectEdit::Volume,
        );
        let (l, _) = fx.audio(&project.render_plan().unwrap(), SeqFrame(0));
        let level = peak(&l, 0.5, 1.5);
        if silent {
            assert_eq!(level, 0.0, "{volume}");
        } else {
            let want = 0.5 * 10f32.powf(-95.0 / 20.0);
            assert!((level - want).abs() < want * 0.01, "{volume}: {level} vs {want}");
        }
    }
}

/// 패너 밸런스 `p`(−1–1)의 (왼쪽, 오른쪽) 배율(FilmCraft `pan_gains`).
fn pan_gains(p: f64) -> (f32, f32) {
    let a = (p + 1.0) * std::f64::consts::FRAC_PI_4;
    let k = std::f64::consts::SQRT_2;
    ((a.cos() * k).min(1.0) as f32, (a.sin() * k).min(1.0) as f32)
}

#[test]
fn bypass_channel_volume_and_panner_follow_filmcraft() {
    let fx = Fixture::new();
    let mut project = Project::new();
    project.load_media(fx.sound("tone.wav", "0.125*sin(2*PI*1000*t)|0.125*sin(2*PI*1000*t)", "stereo", 2));
    let sides = |project: &Project| {
        let (l, r) = fx.audio(&project.render_plan().unwrap(), SeqFrame(0));
        (peak(&l, 0.5, 1.5), peak(&r, 0.5, 1.5))
    };
    let close = |(l, r): (f32, f32), (wl, wr): (f32, f32)| (l - wl).abs() < 1e-4 && (r - wr).abs() < 1e-4;
    // 패너 +50: 왼쪽 −3.34dB(0.541), 오른쪽 그대로(−18.06 → −23.40 / −18.06).
    set_effects(
        &mut project,
        Effects {
            balance: 500,
            ..Default::default()
        },
        EffectEdit::Panner,
    );
    let got = sides(&project);
    assert!(
        (db(got.0) + 23.40).abs() < 0.01 && (db(got.1) + 18.06).abs() < 0.01,
        "{got:?}"
    );
    // 끝까지 왼쪽이면 오른쪽은 무음, 왼쪽은 그대로.
    set_effects(
        &mut project,
        Effects {
            balance: -1000,
            ..Default::default()
        },
        EffectEdit::Panner,
    );
    assert!(close(sides(&project), (0.125, 0.0)), "{:?}", sides(&project));
    // 채널 볼륨: 왼쪽 −6dB, 오른쪽 +6dB에 게인(+3dB)·볼륨(−3dB)이 곱해진다. 바이패스하면 그 효과만 빠진다.
    let clip = audio_clip(&project);
    project
        .apply(EditCommand::AudioGain {
            clips: vec![clip],
            mode: GainMode::Set(30),
        })
        .unwrap();
    let mixed = Effects {
        gain: 30,
        volume: -30,
        channel: (-60, 60),
        ..Default::default()
    };
    set_effects(&mut project, mixed, EffectEdit::ChannelVolume);
    let half = 0.125 * 10f32.powf(-6.0 / 20.0);
    let double = 0.125 * 10f32.powf(6.0 / 20.0);
    assert!(close(sides(&project), (half, double)), "{:?}", sides(&project));
    set_effects(
        &mut project,
        Effects {
            channel_bypass: true,
            ..mixed
        },
        EffectEdit::ChannelVolume,
    );
    assert!(close(sides(&project), (0.125, 0.125)), "{:?}", sides(&project));
    set_effects(
        &mut project,
        Effects {
            channel_bypass: true,
            volume_bypass: true,
            ..mixed
        },
        EffectEdit::Volume,
    );
    let gained = 0.125 * 10f32.powf(3.0 / 20.0);
    assert!(close(sides(&project), (gained, gained)), "{:?}", sides(&project));
    // 채널 볼륨이 −96dB 이하인 쪽은 무음.
    set_effects(
        &mut project,
        Effects {
            channel: (-960, 0),
            volume: -30,
            ..Default::default()
        },
        EffectEdit::ChannelVolume,
    );
    assert!(close(sides(&project), (0.0, 0.125)), "{:?}", sides(&project));
}

#[test]
fn channel_volume_and_balance_keyframes_change_the_sound_sample_by_sample() {
    let fx = Fixture::new();
    let mut project = Project::new();
    project.load_media(fx.movie("flat.mov", 0.5));
    let clip = audio_clip(&project);
    let key = |project: &mut Project, effects: Effects, edit: EffectEdit, at: i64| {
        project
            .apply(EditCommand::SetEffects {
                clip,
                effects,
                edit,
                at: SeqFrame(at),
            })
            .unwrap();
    };
    // 밸런스: 0초 −100 → 1초 +100(선형). 0.25초는 −50, 0.5초는 가운데, 0.75초는 +50.
    key(
        &mut project,
        Effects {
            balance: -1000,
            ..Default::default()
        },
        EffectEdit::Panner,
        0,
    );
    project
        .apply(EditCommand::ToggleAnimation {
            clip,
            property: katarina_core::Property::Balance,
            at: SeqFrame(0),
        })
        .unwrap();
    key(
        &mut project,
        Effects {
            balance: 1000,
            ..Default::default()
        },
        EffectEdit::Panner,
        30,
    );
    let (l, r) = fx.audio(&project.render_plan().unwrap(), SeqFrame(0));
    for (k, p) in [(0, -1.0), (12_000, -0.5), (24_000, 0.0), (36_000, 0.5), (60_000, 1.0)] {
        let (wl, wr) = pan_gains(p);
        assert!(
            (l[k] - 0.5 * wl).abs() < 1e-3 && (r[k] - 0.5 * wr).abs() < 1e-3,
            "{k}: {} {} vs {wl} {wr}",
            l[k],
            r[k]
        );
    }
    // 가운데부터 재생해도 같다(원본 시각으로 센다).
    let (late, _) = fx.audio(&project.render_plan().unwrap(), SeqFrame(15));
    assert!((late[12_000] - l[36_000]).abs() < 1e-4);

    // 채널 볼륨 왼쪽 키프레임(1초 −96dB → 2초 0dB)과 볼륨 레벨 −6dB, 밸런스는 그대로 움직인다.
    for (left, at) in [(-960, 30), (0, 60)] {
        key(
            &mut project,
            Effects {
                channel: (left, 0),
                volume: -60,
                balance: 1000,
                ..Default::default()
            },
            EffectEdit::ChannelVolume,
            at,
        );
        if at == 30 {
            project
                .apply(EditCommand::ToggleAnimation {
                    clip,
                    property: katarina_core::Property::ChannelLeft,
                    at: SeqFrame(30),
                })
                .unwrap();
        }
    }
    let (l, r) = fx.audio(&project.render_plan().unwrap(), SeqFrame(0));
    let level = 0.5 * 10f32.powf(-6.0 / 20.0);
    // 1초: 왼쪽 −96dB(무음). 1.5초: −48dB. 2초 뒤: 0dB. 밸런스가 +100이라 왼쪽은 그래도 0이다.
    assert_eq!(l[48_000], 0.0);
    assert!((r[72_000] - level).abs() < 1e-3, "{}", r[72_000]);
    // 밸런스 시계를 끄고(그 자리 값이 남는다) 가운데로 하면 채널 볼륨이 보인다. 1.5초의 채널 볼륨은 선 위의
    // 값(−48dB) 그대로 둔다.
    project
        .apply(EditCommand::ToggleAnimation {
            clip,
            property: katarina_core::Property::Balance,
            at: SeqFrame(45),
        })
        .unwrap();
    key(
        &mut project,
        Effects {
            channel: (-480, 0),
            volume: -60,
            balance: 0,
            ..Default::default()
        },
        EffectEdit::Panner,
        45,
    );
    let (l, _) = fx.audio(&project.render_plan().unwrap(), SeqFrame(0));
    let want = level * 10f32.powf(-48.0 / 20.0);
    assert!((l[72_000] - want).abs() < want * 0.02, "{} vs {want}", l[72_000]);
    assert!((l[120_000] - level).abs() < 1e-3, "{}", l[120_000]);
}

impl Fixture {
    /// 4초짜리 30fps 회색 화면과 크기가 일정한 소리(`level`, 48kHz 스테레오).
    fn movie(&self, name: &str, level: f32) -> MediaInfo {
        let path = self.path(name);
        kit::run(
            Command::new(&self.tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
                .arg("color=c=gray:s=64x36:r=30:d=4")
                .args(["-f", "lavfi", "-i"])
                .arg(format!("aevalsrc={level}|{level}:s=48000:d=4"))
                .args(["-c:v", "libx264", "-c:a", "pcm_f32le"])
                .arg(&path),
        );
        probe(&self.tools, &path).unwrap()
    }
}

/// 진행 `p`에서 (나가는 쪽, 들어오는 쪽) 크기(FilmCraft `crates/render/src/transitions.rs`의 `audio_gains`).
fn curve(kind: TransitionKind, p: f64) -> (f64, f64) {
    match kind {
        TransitionKind::ConstantGain => (1.0 - p, p),
        TransitionKind::ExponentialFade => ((1.0 - p).powi(3), 1.0 - (1.0 - p).powi(3)),
        _ => (
            (p * std::f64::consts::FRAC_PI_2).cos(),
            (p * std::f64::consts::FRAC_PI_2).sin(),
        ),
    }
}

#[test]
fn audio_transitions_fade_and_crossfade_with_their_own_curves() {
    let fx = Fixture::new();
    let (light, dark) = (fx.movie("light.mov", 0.5), fx.movie("dark.mov", 0.25));
    for kind in [
        TransitionKind::ConstantGain,
        TransitionKind::ExponentialFade,
        TransitionKind::ConstantPower,
    ] {
        // 한쪽 페이드: 처음 1초는 커지고 끝 1초는 줄어든다.
        let mut project = Project::new();
        project.load_media(light.clone());
        for at in [0, 120] {
            project
                .apply(EditCommand::ApplyTransition {
                    kind,
                    at: SeqFrame(at),
                    clips: Vec::new(),
                })
                .unwrap();
        }
        let (l, r) = fx.audio(&project.render_plan().unwrap(), SeqFrame(0));
        for p in [0.0, 0.25, 0.5, 0.75] {
            let k = (p * 48_000.0) as usize;
            let (out, rise) = curve(kind, p);
            assert!((f64::from(l[k]) - 0.5 * rise).abs() < 1e-4, "{kind:?} in {p}: {}", l[k]);
            assert!((r[k] - l[k]).abs() < 1e-6);
            let fall = l[144_000 + k];
            assert!((f64::from(fall) - 0.5 * out).abs() < 1e-4, "{kind:?} out {p}: {fall}");
        }
        // 재생을 페이드 중간에서 시작해도 같은 크기다.
        let (late, _) = fx.audio(&project.render_plan().unwrap(), SeqFrame(15));
        assert!((late[100] - l[24_000 + 100]).abs() < 1e-5, "{kind:?} late start");

        // 두 클립 사이(컷 90, 75–105): 밝은 클립(0.5)이 줄고 어두운 클립(0.25)이 커지며 더해진다.
        project.load_media(light.clone());
        project.apply(EditCommand::Import(dark.clone())).unwrap();
        let second = project.assets()[1].id;
        let seq = project.sequence().unwrap();
        let (v1, a1, first) = (
            seq.video_tracks()[0].id,
            seq.audio_tracks()[0].id,
            seq.video_tracks()[0].clips()[0].id,
        );
        project
            .apply(EditCommand::Trim {
                clip: first,
                edge: katarina_core::Edge::Out,
                delta: -30,
                ripple: false,
                linked: true,
            })
            .unwrap();
        project
            .apply(EditCommand::Place {
                asset: second,
                source_in: Tick(katarina_core::TICKS_PER_SECOND as i64),
                frames: 90,
                at: SeqFrame(90),
                video: Some(katarina_core::PlaceTrack::Track(v1)),
                audio: Some(katarina_core::PlaceTrack::Track(a1)),
                insert: false,
            })
            .unwrap();
        project
            .apply(EditCommand::ApplyTransition {
                kind,
                at: SeqFrame(90),
                clips: Vec::new(),
            })
            .unwrap();
        let (l, _) = fx.audio(&project.render_plan().unwrap(), SeqFrame(0));
        for p in [0.0, 0.25, 0.5, 0.75] {
            let k = 75 * 1600 + (p * 48_000.0) as usize;
            let (out, rise) = curve(kind, p);
            let want = 0.5 * out + 0.25 * rise;
            assert!(
                (f64::from(l[k]) - want).abs() < 1e-4,
                "{kind:?} mix {p}: {} vs {want}",
                l[k]
            );
        }
    }
}
