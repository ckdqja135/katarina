//! 실제 FFmpeg로 기본 사운드를 표본 단위로 잰다: 라우드니스 자동 일치(목표 ±0.5 LU, 모노는 한 채널), 더킹 키프레임의
//! 자리와 깊이, 그리고 컨트롤이 소리를 바꾸는지(럼블 감소, 험 제거, 클립 볼륨, 팬, 음소거). FilmCraft
//! `crates/engine/src/essential_sound_tests.rs`를 옮겨 왔다.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::AtomicBool;

use katarina_core::essential::LoudnessMatch;
use katarina_core::{
    AudioType, ClipId, EditCommand, EditError, MediaInfo, PlaceTrack, Project, RenderPlan, Section, SeqFrame, Setting,
    SlotId, TICKS_PER_SECOND,
};
use katarina_media::decode::{audio_command, ducking_envelope, integrated_loudness};
use katarina_media::loudness::Loudness;
use katarina_media::{FfmpegTools, probe};
use katarina_testkit as kit;

const SR: f64 = 48_000.0;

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

    /// 계획의 소리를 처음부터 끝까지 48kHz 스테레오로(왼쪽, 오른쪽).
    fn audio(&self, plan: &RenderPlan) -> (Vec<f32>, Vec<f32>) {
        let raw = kit::f32_samples(&kit::run(
            &mut audio_command(&self.tools, plan, SeqFrame(0), 48_000).unwrap(),
        ));
        let pairs = raw.as_chunks::<2>().0;
        (
            pairs.iter().map(|p| p[0]).collect(),
            pairs.iter().map(|p| p[1]).collect(),
        )
    }

    /// 프로젝트 전체를 섞은 소리의 통합 음량(LUFS).
    fn mix_lufs(&self, p: &Project) -> f64 {
        let (l, r) = self.audio(&p.render_plan().unwrap());
        let mut meter = Loudness::new(48_000);
        let interleaved: Vec<f32> = l.iter().zip(&r).flat_map(|(a, b)| [*a, *b]).collect();
        meter.push(&interleaved);
        meter.integrated()
    }

    /// 앱의 "자동 일치"와 같은 길: 클립마다 재고 한 단계로 쓴다. 잰 값(일치 게인 전)들을 돌려준다.
    fn auto_match(&self, p: &mut Project, clips: &[ClipId], target: Option<i32>) -> Vec<LoudnessMatch> {
        let cancel = AtomicBool::new(false);
        let matches: Vec<LoudnessMatch> = p
            .loudness_probes(clips, target)
            .iter()
            .filter_map(|probe| {
                let lufs = integrated_loudness(&self.tools, &probe.plan, probe.mono, &cancel).unwrap();
                probe.result(lufs)
            })
            .collect();
        // 같은 값으로 다시 맞추면 바뀌는 것이 없다.
        match p.apply(EditCommand::MatchLoudness {
            matches: matches.clone(),
            at: SeqFrame(0),
        }) {
            Ok(()) | Err(EditError::Unchanged) => {}
            Err(e) => panic!("{e:?}"),
        }
        matches
    }

    /// 앱의 "키프레임 생성"과 같은 길.
    fn generate_ducking(&self, p: &mut Project, clips: &[ClipId]) {
        let cancel = AtomicBool::new(false);
        let keys = p
            .duck_probes(clips)
            .unwrap()
            .iter()
            .map(|probe| probe.keys(&ducking_envelope(&self.tools, probe, &cancel).unwrap()))
            .collect();
        p.apply(EditCommand::GenerateDucking { keys }).unwrap();
    }
}

/// 말소리 비슷한 신호: 135 Hz와 배음(6 dB/옥타브로 줄어든다)을 초당 4.5음절로 흔들고 `gate`가 참일 때만.
fn speech(amp: f64, gate: &str) -> String {
    let voice = "(sin(2*PI*135*t)+0.5*sin(2*PI*270*t)+0.33*sin(2*PI*405*t)+0.25*sin(2*PI*540*t))";
    format!("{amp}*{voice}*(0.6-0.4*cos(2*PI*4.5*t))*{gate}")
}

fn stereo(expr: &str) -> String {
    format!("{expr}|{expr}")
}

fn a(p: &Project, n: usize) -> katarina_core::TrackId {
    p.sequence().unwrap().audio_tracks()[n].id
}

fn first_clip(p: &Project, track: usize) -> ClipId {
    p.sequence().unwrap().audio_tracks()[track].clips()[0].id
}

fn clip(p: &Project, id: ClipId) -> katarina_core::Clip {
    p.sequence().unwrap().clip(id).unwrap().1.clone()
}

fn set(p: &mut Project, id: ClipId, setting: Setting) {
    p.apply(EditCommand::SetEssential {
        clips: vec![id],
        setting,
        at: SeqFrame(0),
    })
    .unwrap();
}

fn set_type(p: &mut Project, id: ClipId, kind: AudioType) {
    p.apply(EditCommand::SetAudioType {
        clips: vec![id],
        kind,
        at: SeqFrame(0),
    })
    .unwrap();
}

/// `f` 성분의 크기(한 칸 DFT).
fn tone_amp(x: &[f32], f: f64) -> f64 {
    let (mut re, mut im) = (0.0f64, 0.0f64);
    for (i, v) in x.iter().enumerate() {
        let w = std::f64::consts::TAU * f * i as f64 / SR;
        re += f64::from(*v) * w.cos();
        im += f64::from(*v) * w.sin();
    }
    2.0 * (re * re + im * im).sqrt() / x.len() as f64
}

fn secs(a: f64, b: f64) -> std::ops::Range<usize> {
    (a * SR) as usize..(b * SR) as usize
}

fn db(x: f64) -> f64 {
    20.0 * x.max(1e-12).log10()
}

#[test]
fn auto_match_hits_the_target_loudness() {
    let fx = Fixture::new();
    let quiet = stereo(&speech(0.05, "lt(mod(t,3),2.2)"));
    let loud = stereo(&speech(0.5, "lt(mod(t,2),1.5)"));
    for (name, sig, chain, target) in [
        ("quiet.wav", &quiet, false, None),
        ("loud.wav", &loud, false, None),
        ("chain.wav", &quiet, true, Some(-160)),
    ] {
        let mut p = Project::new();
        p.load_media(fx.sound(name, sig, "stereo", 12));
        let c = first_clip(&p, 0);
        set_type(&mut p, c, AudioType::Dialogue);
        if chain {
            for slot in [SlotId::Rumble, SlotId::Noise, SlotId::Dynamics, SlotId::Eq] {
                set(&mut p, c, Setting::SlotOn(slot, true));
            }
        }
        let want = f64::from(target.unwrap_or(-230)) / 10.0;
        let m = fx.auto_match(&mut p, &[c], target);
        let got = fx.mix_lufs(&p);
        println!(
            "auto-match {name}: measured {:.1} LUFS → mix {got:.3} LUFS (target {want})",
            f64::from(m[0].measured) / 10.0
        );
        assert!((got - want).abs() <= 0.5, "mix {got} LUFS, target {want}");
        let st = clip(&p, c).essential.unwrap();
        assert_eq!(st.loudness.target, target.or(Some(-230)));
        assert_eq!(
            clip(&p, c).effects.gain,
            st.loudness.gain,
            "the match gain is clip gain"
        );
        // 다시 맞춰도 그대로이고, 라우드니스를 끄면 게인이 빠진다.
        fx.auto_match(&mut p, &[c], target);
        assert!((fx.mix_lufs(&p) - want).abs() <= 0.5);
        set(&mut p, c, Setting::Section(Section::Loudness, false));
        assert_eq!(clip(&p, c).effects.gain, 0);
    }
}

/// FilmCraft #296: 같은 말소리를 모노 WAV와 양쪽이 같은 스테레오 WAV로 가져오면 3.01 LU 떨어져 재고(스테레오가 두 배의
/// 에너지), 스테레오 파일에서 채널 하나를 고른 클립은 모노로 잰다.
#[test]
fn auto_match_measures_a_mono_clip_as_one_channel() {
    let fx = Fixture::new();
    let sig = speech(0.3, "lt(mod(t,3),2.2)");
    let mut p = Project::new();
    p.load_media(fx.sound("pair.wav", &stereo(&sig), "stereo", 12));
    p.apply(EditCommand::Import(fx.sound("mono.wav", &sig, "mono", 12)))
        .unwrap();
    let mono_asset = p.assets().last().unwrap().id;
    let frames = p.sequence().unwrap().duration();
    p.apply(EditCommand::Place {
        asset: mono_asset,
        source_in: katarina_core::Tick(0),
        frames,
        at: SeqFrame(0),
        video: None,
        audio: Some(PlaceTrack::Track(a(&p, 1))),
        insert: false,
    })
    .unwrap();
    let (stereo_clip, mono_clip) = (first_clip(&p, 0), first_clip(&p, 1));
    for c in [stereo_clip, mono_clip] {
        set_type(&mut p, c, AudioType::Dialogue);
    }
    let measured = |p: &mut Project, c: ClipId| f64::from(fx.auto_match(p, &[c], Some(-230))[0].measured) / 10.0;
    let (two, one) = (measured(&mut p, stereo_clip), measured(&mut p, mono_clip));
    println!("stereo (dual mono) {two:.1} LUFS, mono {one:.1} LUFS");
    assert!(
        (two - one - 3.0103).abs() <= 0.15,
        "dual mono {two} should read 3.01 LU above mono {one}"
    );
    assert!((f64::from(clip(&p, mono_clip).essential.unwrap().loudness.gain) / 10.0 - (-23.0 - one)).abs() <= 0.1);
    // 고른 채널 하나는 양쪽에 같이 들리고 모노로 잰다.
    p.apply(EditCommand::SetClipChannels {
        clips: vec![stereo_clip],
        channels: vec![0],
    })
    .unwrap();
    let picked = measured(&mut p, stereo_clip);
    assert!((picked - one).abs() <= 0.15, "mono pick {picked} LUFS, mono {one} LUFS");
}

#[test]
fn ducking_generates_volume_keyframes_under_dialogue() {
    let fx = Fixture::new();
    // 대화는 [2, 4]초와 [6, 7.5]초, 음악은 10초 내내 220 Hz와 330 Hz.
    let dialogue = stereo(&speech(0.4, "(between(t,2,4)+between(t,6,7.5))"));
    let music = stereo("0.2*sin(2*PI*220*t)+0.1*sin(2*PI*330*t)");
    let mut p = Project::new();
    p.load_media(fx.sound("dialogue.wav", &dialogue, "stereo", 10));
    p.apply(EditCommand::Import(fx.sound("music.wav", &music, "stereo", 10)))
        .unwrap();
    let music_asset = p.assets().last().unwrap().id;
    let frames = p.sequence().unwrap().duration();
    p.apply(EditCommand::Place {
        asset: music_asset,
        source_in: katarina_core::Tick(0),
        frames,
        at: SeqFrame(0),
        video: None,
        audio: Some(PlaceTrack::Track(a(&p, 1))),
        insert: false,
    })
    .unwrap();
    let (talk, song) = (first_clip(&p, 0), first_clip(&p, 1));
    set_type(&mut p, talk, AudioType::Dialogue);
    set_type(&mut p, song, AudioType::Music);
    set(&mut p, song, Setting::Section(Section::Ducking, true));
    // 음악의 기본값: 대화 아래로 −15 dB, 페이드 0.8초.
    let d = clip(&p, song).essential.unwrap().ducking;
    assert_eq!((d.against, d.reduce, d.fade), (vec![AudioType::Dialogue], -150, 800));
    fx.generate_ducking(&mut p, &[song]);
    let seconds = |p: &Project| -> Vec<(f64, i32)> {
        clip(p, song)
            .keyframes
            .volume
            .iter()
            .map(|k| (k.at.0 as f64 / TICKS_PER_SECOND as f64, k.value.0))
            .collect()
    };
    let got = seconds(&p);
    println!("ducking keyframes: {got:?}");
    let want = [
        (1.2, 0),
        (2.0, -150),
        (4.0, -150),
        (4.8, 0),
        (5.2, 0),
        (6.0, -150),
        (7.5, -150),
        (8.3, 0),
    ];
    assert_eq!(got.len(), want.len(), "{got:?}");
    for ((t, v), (wt, wv)) in got.iter().zip(want) {
        assert!((t - wt).abs() <= 0.06, "keyframe at {t} s, expected {wt} s");
        assert_eq!(*v, wv);
    }
    assert!(clip(&p, song).essential.unwrap().ducking.enabled);
    // 음악만 들으면 대화 동안 15 dB 줄어 있다.
    p.apply(EditCommand::Enable { clips: vec![talk] }).unwrap();
    let (l, _) = fx.audio(&p.render_plan().unwrap());
    let during = tone_amp(&l[secs(2.5, 3.5)], 220.0);
    let between = tone_amp(&l[secs(0.2, 1.0)], 220.0);
    println!("music 220 Hz: {:.2} dB ducked vs open", db(during / between));
    assert!((db(during / between) + 15.0).abs() < 0.3);
    p.apply(EditCommand::Enable { clips: vec![talk] }).unwrap();
    // 깊이를 바꿔 다시 만들면 쌓이지 않고 바뀐다. 되돌리면 앞 키프레임이 돌아온다.
    set(&mut p, song, Setting::Reduce(-60));
    fx.generate_ducking(&mut p, &[song]);
    let again = seconds(&p);
    assert_eq!(again.len(), 8);
    assert!(again.iter().all(|(_, v)| *v == 0 || *v == -60), "{again:?}");
    p.undo();
    assert!(seconds(&p).iter().any(|(_, v)| *v == -150));
    // 대화를 음소거하면 트리거가 아니다: 키프레임 없이 평평하다.
    set(&mut p, talk, Setting::Mute(true));
    fx.generate_ducking(&mut p, &[song]);
    assert!(seconds(&p).is_empty());
}

#[test]
fn controls_change_the_sound() {
    let fx = Fixture::new();
    // 25 Hz 럼블, 60 Hz 험, 1 kHz 소리.
    let sig = stereo("0.1*sin(2*PI*25*t)+0.05*sin(2*PI*60*t)+0.1*sin(2*PI*1000*t)");
    let mut p = Project::new();
    p.load_media(fx.sound("tones.wav", &sig, "stereo", 4));
    let c = first_clip(&p, 0);
    let window = secs(1.0, 3.5);
    let (dry, _) = fx.audio(&p.render_plan().unwrap());
    let level = |x: &[f32], f: f64| tone_amp(&x[window.clone()], f);
    set_type(&mut p, c, AudioType::Dialogue);
    // 럼블 감소(양 5, 90 Hz 하이패스): 25 Hz가 15 dB 넘게 줄고 1 kHz는 그대로다.
    set(&mut p, c, Setting::SlotOn(SlotId::Rumble, true));
    let (wet, _) = fx.audio(&p.render_plan().unwrap());
    let rumble = db(level(&wet, 25.0) / level(&dry, 25.0));
    let tone = db(level(&wet, 1000.0) / level(&dry, 1000.0));
    println!("Reduce Rumble: 25 Hz {rumble:.1} dB, 1 kHz {tone:.2} dB");
    assert!(rumble < -15.0 && tone.abs() < 0.5);
    // 험 제거(60 Hz, 양 5): 60 Hz가 20 dB 넘게 준다. 구역을 끄면 둘 다 돌아온다.
    set(&mut p, c, Setting::SlotOn(SlotId::DeHum, true));
    let (wet, _) = fx.audio(&p.render_plan().unwrap());
    let hum = db(level(&wet, 60.0) / level(&dry, 60.0));
    println!("DeHum: 60 Hz {hum:.1} dB");
    assert!(hum < -20.0);
    set(&mut p, c, Setting::Section(Section::Repair, false));
    let (off, _) = fx.audio(&p.render_plan().unwrap());
    assert!(db(level(&off, 60.0) / level(&dry, 60.0)).abs() < 0.2);
    // 클립 볼륨 −6 dB.
    set(&mut p, c, Setting::VolumeOn(true));
    set(&mut p, c, Setting::VolumeLevel(-60));
    let (quiet, _) = fx.audio(&p.render_plan().unwrap());
    let gain = db(level(&quiet, 1000.0) / level(&dry, 1000.0));
    println!("Clip Volume: {gain:.3} dB");
    assert!((gain + 6.0).abs() < 0.05);
    // 음소거: 들리는 소리가 없다(계획에 트랙이 없어 FFmpeg를 부르지 않는다).
    set(&mut p, c, Setting::Mute(true));
    assert!(p.render_plan().unwrap().audio.is_empty());
    // 효과음의 팬 +60: 오른쪽으로(왼쪽이 줄고 오른쪽은 그대로, 밸런스).
    set_type(&mut p, c, AudioType::Sfx);
    set(&mut p, c, Setting::Section(Section::Pan, true));
    set(&mut p, c, Setting::Pan(600));
    let (l, r) = fx.audio(&p.render_plan().unwrap());
    let (left, right) = (
        db(level(&l, 1000.0) / level(&dry, 1000.0)),
        db(level(&r, 1000.0) / level(&dry, 1000.0)),
    );
    println!("SFX Pan +60: left {left:.2} dB, right {right:.2} dB");
    assert!(left < -5.0 && right.abs() < 0.1);
    // 유형을 지우면 원래 소리다.
    p.apply(EditCommand::ClearAudioType {
        clips: vec![c],
        at: SeqFrame(0),
    })
    .unwrap();
    let (back, _) = fx.audio(&p.render_plan().unwrap());
    let d = back[window.clone()]
        .iter()
        .zip(&dry[window.clone()])
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(d < 1e-5, "max diff {d}");
}
