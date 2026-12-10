//! 기본 사운드 편집: 오디오 유형, 설정이 클립 효과·게인·볼륨·패너가 되는 규칙, 사전 설정, 음소거, 자동 일치와 더킹이 쓰는
//! 값. FilmCraft의 테스트(`crates/project/src/essential.rs`, `crates/engine/src/essential_sound_tests.rs`)를 옮겨 왔다.

use std::path::PathBuf;

use katarina_core::essential::{DEFAULT_PRESET, DuckKeys, LoudnessMatch, builtin_presets};
use katarina_core::{
    AudioStreamInfo, AudioType, ClipId, EditCommand, EditError, EssentialSound, FrameRate, FxKind, MediaInfo,
    MediaKind, Project, Property, Section, SeqFrame, Setting, SlotId, Tick, TrackKind, VideoStreamInfo,
};

/// 10초짜리 영상(소리 있음)을 V1·A1에 놓은 프로젝트와 A1의 클립.
fn loaded() -> (Project, ClipId) {
    let mut p = Project::new();
    p.load_media(MediaInfo {
        path: PathBuf::from("/videos/말.mp4"),
        kind: MediaKind::Movie,
        frame_rate: FrameRate::new(30, 1).unwrap(),
        frame_count: 300,
        video: Some(VideoStreamInfo {
            hdr: None,
            interlaced: false,
            pixel_aspect: None,
            index: 0,
            codec: "h264".into(),
            width: 1280,
            height: 720,
            pix_fmt: "yuv420p".into(),
            color_space: None,
        }),
        audio: Some(AudioStreamInfo {
            index: 1,
            codec: "aac".into(),
            sample_rate: 48_000,
            channels: 2,
        }),
        notices: Vec::new(),
        timecode: None,
        synthetic: None,
        identity: None,
        image_sequence: None,
    });
    let clip = audio_clips(&p)[0];
    (p, clip)
}

fn audio_clips(p: &Project) -> Vec<ClipId> {
    let seq = p.sequence().unwrap();
    seq.tracks()
        .filter(|t| t.kind == TrackKind::Audio)
        .flat_map(|t| t.clips().iter().map(|c| c.id))
        .collect()
}

fn clip(p: &Project, id: ClipId) -> katarina_core::Clip {
    p.sequence().unwrap().clip(id).unwrap().1.clone()
}

fn kinds(p: &Project, id: ClipId) -> Vec<FxKind> {
    clip(p, id).fx.iter().map(|f| f.kind).collect()
}

fn essential(p: &Project, id: ClipId) -> EssentialSound {
    clip(p, id).essential.unwrap()
}

fn set(p: &mut Project, id: ClipId, setting: Setting) -> Result<(), EditError> {
    p.apply(EditCommand::SetEssential {
        clips: vec![id],
        setting,
        at: SeqFrame(0),
    })
}

fn set_type(p: &mut Project, id: ClipId, kind: AudioType) {
    p.apply(EditCommand::SetAudioType {
        clips: vec![id],
        kind,
        at: SeqFrame(0),
    })
    .unwrap();
}

#[test]
fn types_settings_effects_undo_and_clear() {
    let (mut p, a1) = loaded();
    let v1 = p.sequence().unwrap().video_tracks()[0].clips()[0].id;
    // 유형이 없으면 설정을 바꿀 수 없고, 영상 클립은 대상이 아니다.
    assert_eq!(
        set(&mut p, a1, Setting::SlotOn(SlotId::Noise, true)),
        Err(EditError::NoAudioType)
    );
    assert_eq!(
        p.apply(EditCommand::SetAudioType {
            clips: vec![v1],
            kind: AudioType::Dialogue,
            at: SeqFrame(0)
        }),
        Err(EditError::NothingSelected)
    );
    set_type(&mut p, a1, AudioType::Dialogue);
    assert_eq!(essential(&p, a1).kind, AudioType::Dialogue);
    assert_eq!(p.history().last().unwrap().label, "오디오 유형을 대화로 지정");
    set(&mut p, a1, Setting::SlotOn(SlotId::Noise, true)).unwrap();
    set(&mut p, a1, Setting::Amount(SlotId::Noise, 70)).unwrap();
    set(&mut p, a1, Setting::SlotOn(SlotId::Eq, true)).unwrap();
    set(&mut p, a1, Setting::EqPreset("전화".into())).unwrap();
    assert_eq!(kinds(&p, a1), [FxKind::DeNoise, FxKind::ParametricEq]);
    let c = clip(&p, a1);
    assert!(c.fx.iter().all(|f| f.essential));
    assert_eq!(c.fx[0].real(0), 70.0);
    assert_eq!(c.fx[1].real(6), -9.0, "Telephone at amount 5 of 10");
    assert_eq!(p.history().last().unwrap().label, "기본 사운드");
    // 끌기(첫 변경 뒤로 합친다)는 한 단계다.
    let steps = p.history().len();
    set(&mut p, a1, Setting::Amount(SlotId::Noise, 60)).unwrap();
    for v in [50, 40] {
        p.apply_continuing(EditCommand::SetEssential {
            clips: vec![a1],
            setting: Setting::Amount(SlotId::Noise, v),
            at: SeqFrame(0),
        })
        .unwrap();
    }
    assert_eq!(p.history().len(), steps + 1);
    assert_eq!(clip(&p, a1).fx[0].real(0), 40.0);
    p.undo();
    assert_eq!(clip(&p, a1).fx[0].real(0), 70.0);
    p.redo();
    // 유형을 바꾸면 그 유형의 기본 설정이 되고, 지우면 기본 사운드 효과가 모두 빠진다.
    set_type(&mut p, a1, AudioType::Music);
    assert!(kinds(&p, a1).is_empty());
    p.apply(EditCommand::ClearAudioType {
        clips: vec![a1],
        at: SeqFrame(0),
    })
    .unwrap();
    assert!(clip(&p, a1).essential.is_none());
    p.undo();
    p.undo();
    assert_eq!(kinds(&p, a1), [FxKind::DeNoise, FxKind::ParametricEq]);
    // 같은 유형을 다시 지정하면 설정을 지킨다(바뀐 것이 없다).
    assert_eq!(
        p.apply(EditCommand::SetAudioType {
            clips: vec![a1],
            kind: AudioType::Dialogue,
            at: SeqFrame(0)
        }),
        Err(EditError::Unchanged)
    );
    assert_eq!(
        set(&mut p, a1, Setting::EqPreset("없음".into())),
        Err(EditError::UnknownPreset)
    );
}

#[test]
fn effects_are_inserted_in_order_before_user_effects_and_keep_their_keyframes() {
    let (mut p, a1) = loaded();
    p.apply(EditCommand::ApplyFx {
        clips: vec![a1],
        kind: FxKind::Delay,
    })
    .unwrap();
    set_type(&mut p, a1, AudioType::Dialogue);
    for s in [
        Setting::SlotOn(SlotId::DeEss, true),
        Setting::SlotOn(SlotId::Reverb, true),
        Setting::SlotOn(SlotId::Rumble, true),
    ] {
        set(&mut p, a1, s).unwrap();
    }
    assert_eq!(
        kinds(&p, a1),
        [FxKind::Highpass, FxKind::DeEsser, FxKind::StudioReverb, FxKind::Delay]
    );
    // 효과 컨트롤에서 하이패스 차단에 키프레임을 찍는다(프레임 0에 90 Hz, 프레임 100에 200 Hz).
    for (frame, value) in [(0, None), (100, Some(200))] {
        if let Some(v) = value {
            p.apply(EditCommand::SetFx {
                clip: a1,
                index: 0,
                values: vec![v],
                reset: false,
                at: SeqFrame(frame),
            })
            .unwrap();
        } else {
            p.apply(EditCommand::ToggleFxAnimation {
                clip: a1,
                index: 0,
                param: 0,
                at: SeqFrame(frame),
            })
            .unwrap();
        }
    }
    // 다른 슬라이더를 바꿔도 그 키프레임은 남는다.
    set(&mut p, a1, Setting::SlotOn(SlotId::Noise, true)).unwrap();
    assert_eq!(
        kinds(&p, a1),
        [
            FxKind::Highpass,
            FxKind::DeNoise,
            FxKind::DeEsser,
            FxKind::StudioReverb,
            FxKind::Delay
        ]
    );
    let hp = clip(&p, a1).fx[0].clone();
    assert_eq!(hp.keys[&0].len(), 2);
    // 럼블 양을 바꾸면 재생 헤드 자리(프레임 0)의 키프레임이 바뀐다.
    p.apply(EditCommand::SetEssential {
        clips: vec![a1],
        setting: Setting::Amount(SlotId::Rumble, 100),
        at: SeqFrame(0),
    })
    .unwrap();
    let hp = clip(&p, a1).fx[0].clone();
    assert_eq!(hp.keys[&0].len(), 2);
    assert_eq!(hp.value_at(0, Tick(0)), 150);
    assert_eq!(hp.keys[&0][1].value.0, 200);
    // 구역을 끄면 그 효과는 남은 채 꺼지고, 칸을 끄면 효과가 빠진다.
    set(&mut p, a1, Setting::Section(Section::Repair, false)).unwrap();
    set(&mut p, a1, Setting::SlotOn(SlotId::Reverb, false)).unwrap();
    let c = clip(&p, a1);
    assert!(!c.fx[0].enabled && !c.fx[1].enabled && !c.fx[2].enabled);
    assert_eq!(
        kinds(&p, a1),
        [FxKind::Highpass, FxKind::DeNoise, FxKind::DeEsser, FxKind::Delay]
    );
    // 유형을 지우면 사용자의 효과만 남는다.
    p.apply(EditCommand::ClearAudioType {
        clips: vec![a1],
        at: SeqFrame(0),
    })
    .unwrap();
    assert_eq!(kinds(&p, a1), [FxKind::Delay]);
}

#[test]
fn loudness_gain_clip_volume_and_pan_are_deltas() {
    let (mut p, a1) = loaded();
    // 클립 게인 +2 dB, 볼륨 키프레임 하나.
    p.apply(EditCommand::AudioGain {
        clips: vec![a1],
        mode: katarina_core::GainMode::Set(20),
    })
    .unwrap();
    p.apply(EditCommand::ToggleAnimation {
        clip: a1,
        property: Property::Volume,
        at: SeqFrame(30),
    })
    .unwrap();
    set_type(&mut p, a1, AudioType::Sfx);
    p.apply(EditCommand::MatchLoudness {
        matches: vec![LoudnessMatch {
            clip: a1,
            measured: -180,
            target: -210,
            gain: -50,
        }],
        at: SeqFrame(0),
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "라우드니스 자동 일치");
    let c = clip(&p, a1);
    assert_eq!(c.effects.gain, -30, "2 dB − 5 dB");
    let st = c.essential.unwrap();
    assert_eq!(
        (st.loudness.measured, st.loudness.target, st.loudness.gain),
        (Some(-180), Some(-210), -50)
    );
    // 라우드니스를 끄면 일치 게인이 빠지고, 켜면 다시 들어간다.
    set(&mut p, a1, Setting::Section(Section::Loudness, false)).unwrap();
    assert_eq!(clip(&p, a1).effects.gain, 20);
    set(&mut p, a1, Setting::Section(Section::Loudness, true)).unwrap();
    assert_eq!(clip(&p, a1).effects.gain, -30);
    // 클립 볼륨은 고정 값과 키프레임 모두에 더한다(켜져 있을 때만).
    set(&mut p, a1, Setting::VolumeLevel(-30)).unwrap();
    assert_eq!(clip(&p, a1).effects.volume, 0);
    set(&mut p, a1, Setting::VolumeOn(true)).unwrap();
    let c = clip(&p, a1);
    assert_eq!((c.effects.volume, c.keyframes.volume[0].value.0), (-30, -30));
    // 효과음의 팬은 패너 밸런스다.
    set(&mut p, a1, Setting::Pan(400)).unwrap();
    assert_eq!(clip(&p, a1).effects.balance, 0, "Pan is off");
    set(&mut p, a1, Setting::Section(Section::Pan, true)).unwrap();
    assert_eq!(clip(&p, a1).effects.balance, 400);
    // 유형을 지우면 모두 되돌린다(음소거도 푼다).
    set(&mut p, a1, Setting::Mute(true)).unwrap();
    p.apply(EditCommand::ClearAudioType {
        clips: vec![a1],
        at: SeqFrame(0),
    })
    .unwrap();
    let c = clip(&p, a1);
    assert_eq!(
        (
            c.effects.gain,
            c.effects.volume,
            c.keyframes.volume[0].value.0,
            c.effects.balance
        ),
        (20, 0, 0, 0)
    );
    assert!(!c.is_sound_muted());
}

#[test]
fn presets_apply_force_the_type_and_keep_loudness_volume_and_mute() {
    let (mut p, a1) = loaded();
    let presets = builtin_presets();
    let find = |name: &str| presets.iter().find(|x| x.name == name).unwrap().settings.clone();
    p.apply(EditCommand::ApplySoundPreset {
        clips: vec![a1],
        preset: Box::new(find("팟캐스트 음성")),
        at: SeqFrame(0),
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "사운드 사전 설정 적용");
    assert_eq!(
        kinds(&p, a1),
        [
            FxKind::Highpass,
            FxKind::DeEsser,
            FxKind::DynamicsProcessing,
            FxKind::ParametricEq,
            FxKind::EnhanceSpeech
        ]
    );
    assert_eq!(essential(&p, a1).preset, "팟캐스트 음성");
    // 손으로 바꾸면 사전 설정 이름이 빈다("(사용자 정의)").
    set(&mut p, a1, Setting::SlotOn(SlotId::Reverb, true)).unwrap();
    assert!(essential(&p, a1).preset.is_empty());
    set(&mut p, a1, Setting::VolumeOn(true)).unwrap();
    set(&mut p, a1, Setting::VolumeLevel(-60)).unwrap();
    // 저장한 사전 설정의 이름을 보인다.
    p.apply(EditCommand::NameSoundPreset {
        clips: vec![a1],
        kind: AudioType::Dialogue,
        name: "내 목소리".into(),
    })
    .unwrap();
    assert_eq!(essential(&p, a1).preset, "내 목소리");
    assert_eq!(p.history().last().unwrap().label, "사운드 사전 설정 저장");
    // "(기본값)": 효과는 빠지고 클립 볼륨은 남는다.
    p.apply(EditCommand::ApplySoundPreset {
        clips: vec![a1],
        preset: Box::new(find_kind(&presets, AudioType::Dialogue, DEFAULT_PRESET)),
        at: SeqFrame(0),
    })
    .unwrap();
    assert!(kinds(&p, a1).is_empty());
    assert_eq!(clip(&p, a1).effects.volume, -60);
    // 다른 유형의 사전 설정은 그 유형으로 바꾼다.
    p.apply(EditCommand::ApplySoundPreset {
        clips: vec![a1],
        preset: Box::new(find("왼쪽에서")),
        at: SeqFrame(0),
    })
    .unwrap();
    let c = clip(&p, a1);
    assert_eq!(c.essential.as_ref().unwrap().kind, AudioType::Sfx);
    assert_eq!((c.effects.balance, c.effects.volume), (-600, 0));
}

fn find_kind(presets: &[katarina_core::essential::SoundPreset], kind: AudioType, name: &str) -> EssentialSound {
    presets
        .iter()
        .find(|x| x.settings.kind == kind && x.name == name)
        .unwrap()
        .settings
        .clone()
}

#[test]
fn a_muted_clip_is_silent_in_the_render_plan() {
    let (mut p, a1) = loaded();
    set_type(&mut p, a1, AudioType::Music);
    assert_eq!(p.render_plan().unwrap().audio.len(), 1);
    set(&mut p, a1, Setting::Mute(true)).unwrap();
    // 들리는 클립이 없으면 트랙이 계획에 없다.
    assert!(p.render_plan().unwrap().audio.is_empty());
    set(&mut p, a1, Setting::Mute(false)).unwrap();
    assert_eq!(p.render_plan().unwrap().audio.len(), 1);
}

#[test]
fn ducking_writes_volume_keyframes_and_replaces_them() {
    let (mut p, a1) = loaded();
    assert_eq!(p.duck_probes(&[a1]).err(), Some(EditError::NotDucked));
    set_type(&mut p, a1, AudioType::Dialogue);
    assert_eq!(
        p.duck_probes(&[a1]).err(),
        Some(EditError::NotDucked),
        "dialogue does not duck"
    );
    set_type(&mut p, a1, AudioType::Music);
    // 트리거가 없으면 계획이 없고 키프레임도 없다(기준 레벨로 평평하다).
    let probes = p.duck_probes(&[a1]).unwrap();
    assert!(probes[0].plan.is_none());
    assert_eq!(probes[0].samples, 480_000);
    let flat = probes[0].keys(&[]);
    assert!(flat.keys.is_empty());
    // 사용자의 볼륨 키프레임은 지워진다.
    p.apply(EditCommand::ToggleAnimation {
        clip: a1,
        property: Property::Volume,
        at: SeqFrame(30),
    })
    .unwrap();
    let keys = vec![(Tick(10), -150), (Tick(5), 0)];
    p.apply(EditCommand::GenerateDucking {
        keys: vec![DuckKeys {
            clip: a1,
            base: 0,
            keys,
        }],
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "더킹 키프레임 생성");
    let c = clip(&p, a1);
    assert!(c.essential.as_ref().unwrap().ducking.enabled);
    let got: Vec<(Tick, i32)> = c.keyframes.volume.iter().map(|k| (k.at, k.value.0)).collect();
    assert_eq!(got, [(Tick(5), 0), (Tick(10), -150)]);
    // 유형을 지워도 더킹 키프레임은 남는다.
    p.apply(EditCommand::ClearAudioType {
        clips: vec![a1],
        at: SeqFrame(0),
    })
    .unwrap();
    assert_eq!(clip(&p, a1).keyframes.volume.len(), 2);
}

#[test]
fn auto_match_probes_skip_untyped_clips_and_measure_mono_as_one_channel() {
    let (mut p, a1) = loaded();
    assert!(p.loudness_probes(&[a1], None).is_empty());
    set_type(&mut p, a1, AudioType::Dialogue);
    let probes = p.loudness_probes(&[a1], None);
    assert_eq!(probes.len(), 1);
    assert_eq!(probes[0].target, -230);
    assert!(!probes[0].mono);
    // 클립 자신의 소리만: 볼륨·패너는 빼고 게인은 둔다.
    p.apply(EditCommand::AudioGain {
        clips: vec![a1],
        mode: katarina_core::GainMode::Set(-60),
    })
    .unwrap();
    set(&mut p, a1, Setting::VolumeOn(true)).unwrap();
    set(&mut p, a1, Setting::VolumeLevel(-120)).unwrap();
    let probe = &p.loudness_probes(&[a1], Some(-160))[0];
    assert_eq!(probe.target, -160);
    let seg = probe.plan.audio[0].segments[0];
    assert_eq!((seg.effects.gain, seg.effects.volume), (-60, 0));
    assert_eq!(probe.plan.total_frames, 300);
    // 잰 값에서 지금 일치 게인을 빼고 목표까지의 게인을 구한다.
    let m = probe.result(-30.04).unwrap();
    assert_eq!((m.measured, m.gain), (-300, 140));
    assert!(probe.result(f64::NEG_INFINITY).is_none());
    // 채널 하나를 고른 클립은 모노로 잰다.
    p.apply(EditCommand::SetClipChannels {
        clips: vec![a1],
        channels: vec![1],
    })
    .unwrap();
    assert!(p.loudness_probes(&[a1], None)[0].mono);
}

#[test]
fn old_projects_load_without_essential_sound() {
    let (mut p, a1) = loaded();
    p.apply(EditCommand::ApplyFx {
        clips: vec![a1],
        kind: FxKind::Delay,
    })
    .unwrap();
    let text = p.to_json();
    assert!(!text.contains("essential"), "nothing is written until a type is set");
    let back = Project::from_json(&text).unwrap();
    assert!(clip(&back, a1).essential.is_none());
    assert!(!clip(&back, a1).fx[0].essential);
    // 저장하고 다시 읽으면 그대로다.
    set_type(&mut p, a1, AudioType::Dialogue);
    set(&mut p, a1, Setting::SlotOn(SlotId::Noise, true)).unwrap();
    let back = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(clip(&back, a1), clip(&p, a1));
    assert!(clip(&back, a1).fx[0].essential);
}

#[test]
fn a_muted_clip_in_a_crossfade_is_not_mixed_and_the_other_side_fades() {
    let (mut p, _) = loaded();
    p.apply(EditCommand::AddEdit { at: SeqFrame(150) }).unwrap();
    p.apply(EditCommand::ApplyTransition {
        kind: katarina_core::TransitionKind::ConstantPower,
        at: SeqFrame(150),
        clips: Vec::new(),
    })
    .unwrap();
    let segments = |p: &Project| p.render_plan().unwrap().audio[0].segments.clone();
    assert!(segments(&p).iter().any(|s| s.mix.is_some()));
    let right = audio_clips(&p)[1];
    set_type(&mut p, right, AudioType::Sfx);
    set(&mut p, right, Setting::Mute(true)).unwrap();
    let after = segments(&p);
    assert!(after.iter().all(|s| s.mix.is_none()), "{after:?}");
    assert!(after.iter().any(|s| s.fade.is_some_and(|f| f.out)), "{after:?}");
    // 음소거한 클립 자리는 간격이다.
    assert!(after.last().unwrap().is_gap());
}
