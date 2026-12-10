//! 소리 편집: 클립 게인(오디오 게인 대화상자의 네 방식), 볼륨 바이패스·채널 볼륨·패너, 오디오 전환 종류,
//! 클립 이름 바꾸기. FilmCraft의 테스트(`crates/engine/src/mixer_tests.rs`)를 옮겨 왔다.

use std::path::PathBuf;

use katarina_core::{
    AudioCurve, AudioStreamInfo, ClipId, EditCommand, EditError, EffectEdit, Effects, FrameRate, GainMode, MediaInfo,
    MediaKind, Project, Property, SeqFrame, TrackKind, TransitionKind, VideoStreamInfo,
};

fn fps30() -> FrameRate {
    FrameRate::new(30, 1).unwrap()
}

/// 12초짜리 영상(소리 있음).
fn media(name: &str) -> MediaInfo {
    MediaInfo {
        path: PathBuf::from(format!("/videos/{name}.mp4")),
        kind: MediaKind::Movie,
        frame_rate: fps30(),
        frame_count: 360,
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
    }
}

/// V1·A1에 놓고 100·200에서 나눈 프로젝트(트랙마다 클립 셋).
fn three_pieces() -> Project {
    let mut p = Project::new();
    p.load_media(media("바다"));
    for at in [100, 200] {
        p.apply(EditCommand::AddEdit { at: SeqFrame(at) }).unwrap();
    }
    p
}

fn clips(p: &Project, kind: TrackKind) -> Vec<ClipId> {
    let seq = p.sequence().unwrap();
    let track = seq.tracks().find(|t| t.kind == kind).unwrap();
    track.clips().iter().map(|c| c.id).collect()
}

fn gains(p: &Project, ids: &[ClipId]) -> Vec<i32> {
    let seq = p.sequence().unwrap();
    ids.iter().map(|id| seq.clip(*id).unwrap().1.effects.gain).collect()
}

fn gain(p: &mut Project, clips: &[ClipId], mode: GainMode) -> Result<(), EditError> {
    p.apply(EditCommand::AudioGain {
        clips: clips.to_vec(),
        mode,
    })
}

#[test]
fn audio_gain_modes_match_filmcraft() {
    let mut p = three_pieces();
    let a = clips(&p, TrackKind::Audio);
    // 게인 조정은 더하고, 게인 설정은 바꾼다.
    gain(&mut p, &a, GainMode::Adjust(-20)).unwrap();
    assert_eq!(gains(&p, &a), [-20, -20, -20]);
    gain(&mut p, &a, GainMode::Adjust(10)).unwrap();
    assert_eq!(gains(&p, &a), [-10, -10, -10]);
    gain(&mut p, &a, GainMode::Set(30)).unwrap();
    assert_eq!(gains(&p, &a), [30, 30, 30]);
    assert_eq!(p.history().last().unwrap().label, "오디오 게인");

    // 피크(게인 전): −10, −6, −20 dB.
    let peaks = vec![(a[0], -1000), (a[1], -600), (a[2], -2000)];
    // 최대 피크 정규화: 가장 큰 (피크 + 게인) = −3이 −1이 되게 모두 +2dB(차이는 그대로).
    gain(
        &mut p,
        &a,
        GainMode::NormalizeMax {
            target: -10,
            peaks: peaks.clone(),
        },
    )
    .unwrap();
    assert_eq!(gains(&p, &a), [50, 50, 50]);
    let loudest = (0..3).map(|i| peaks[i].1 / 10 + gains(&p, &a)[i]).max().unwrap();
    assert_eq!(loudest, -10);
    // 모든 피크 정규화: 클립마다 −6dB에 닿게(지금 게인은 버린다).
    gain(
        &mut p,
        &a,
        GainMode::NormalizeAll {
            target: -60,
            peaks: peaks.clone(),
        },
    )
    .unwrap();
    assert_eq!(gains(&p, &a), [40, 0, 140]);
    // 0.01dB 피크는 0.1dB 게인으로 반올림한다.
    gain(
        &mut p,
        &a[..1],
        GainMode::NormalizeAll {
            target: 0,
            peaks: vec![(a[0], -1806)],
        },
    )
    .unwrap();
    assert_eq!(gains(&p, &a[..1]), [181]);
    // 잴 소리가 없으면 정규화할 수 없다.
    assert_eq!(
        gain(
            &mut p,
            &a,
            GainMode::NormalizeMax {
                target: 0,
                peaks: Vec::new()
            }
        ),
        Err(EditError::NoAudio)
    );
}

#[test]
fn audio_gain_writes_only_audio_clips_and_undoes_in_one_step() {
    let mut p = three_pieces();
    let (v, a) = (clips(&p, TrackKind::Video), clips(&p, TrackKind::Audio));
    // 연결된 영상과 소리를 함께 골라도 소리에만 쓴다.
    gain(&mut p, &[v[0], a[0]], GainMode::Set(-60)).unwrap();
    assert_eq!((gains(&p, &v[..1]), gains(&p, &a[..1])), (vec![0], vec![-60]));
    let steps = p.history().len();
    p.undo();
    assert_eq!(gains(&p, &a[..1]), [0]);
    p.redo();
    assert_eq!(gains(&p, &a[..1]), [-60]);
    assert_eq!(p.history().len(), steps);
    // 영상 클립만 고르면 바꿀 것이 없다(작업 내역에 남지 않는다).
    assert_eq!(gain(&mut p, &v, GainMode::Set(-60)), Err(EditError::NothingSelected));
    assert_eq!(gain(&mut p, &a[..1], GainMode::Set(-60)), Err(EditError::Unchanged));
    assert_eq!(p.history().len(), steps);
    // 게인이 다른 조각은 렌더 계획에서 합쳐지지 않는다.
    let plan = p.render_plan().unwrap();
    let audio: Vec<i32> = plan.audio[0].segments.iter().map(|s| s.effects.gain).collect();
    assert_eq!(audio, [-60, 0]);
}

#[test]
fn audio_gain_is_clamped_to_96_db() {
    let mut p = three_pieces();
    let a = clips(&p, TrackKind::Audio);
    for (mode, want) in [
        (GainMode::Set(-2000), -960),
        (GainMode::Set(2000), 960),
        (GainMode::Adjust(-4000), -960),
        (GainMode::Adjust(2000), 960),
    ] {
        gain(&mut p, &a[..1], mode).unwrap();
        assert_eq!(gains(&p, &a[..1]), [want]);
    }
    // 소리가 전혀 없는 클립(−180dB)을 모든 피크 정규화하면 +96dB로 맞춘다(FilmCraft와 같다).
    gain(
        &mut p,
        &a[1..2],
        GainMode::NormalizeAll {
            target: 0,
            peaks: vec![(a[1], -18_000)],
        },
    )
    .unwrap();
    assert_eq!(gains(&p, &a[1..2]), [960]);
}

#[test]
fn constant_gain_and_exponential_fade_are_audio_crossfades() {
    for (kind, name) in [
        (TransitionKind::ConstantGain, "일정 게인"),
        (TransitionKind::ExponentialFade, "지수 페이드"),
    ] {
        assert_eq!(
            (kind.name(), kind.track(), kind.mixes()),
            (name, TrackKind::Audio, true)
        );
    }
    let mut p = three_pieces();
    p.apply(EditCommand::ApplyTransition {
        kind: TransitionKind::ConstantPower,
        at: SeqFrame(100),
        clips: Vec::new(),
    })
    .unwrap();
    let id = p.sequence().unwrap().audio_tracks()[0].transitions()[0].id;
    let set = |p: &mut Project, kind| {
        p.apply(EditCommand::SetTransitionKind {
            transitions: vec![id],
            kind,
        })
    };
    // 종류를 바꾸면 소리를 섞는 곡선이 바뀐다(영상 전환으로는 바꿀 수 없다).
    for (kind, curve, label) in [
        (
            TransitionKind::ExponentialFade,
            AudioCurve::Exponential,
            "지수 페이드 적용",
        ),
        (TransitionKind::ConstantGain, AudioCurve::ConstantGain, "일정 게인 적용"),
    ] {
        set(&mut p, kind).unwrap();
        assert_eq!(p.history().last().unwrap().label, label);
        let plan = p.render_plan().unwrap();
        let mix = plan.audio[0].segments.iter().find_map(|s| s.mix).expect("a crossfade");
        assert_eq!(mix.curve, curve);
    }
    assert!(set(&mut p, TransitionKind::CrossDissolve).is_err());
    // 한쪽 페이드도 같은 곡선이다(영상 페이드는 기본값을 갖지만 쓰지 않는다).
    for kind in [TransitionKind::ExponentialFade, TransitionKind::CrossDissolve] {
        p.apply(EditCommand::ApplyTransition {
            kind,
            at: SeqFrame(0),
            clips: Vec::new(),
        })
        .unwrap();
    }
    let plan = p.render_plan().unwrap();
    assert_eq!(plan.audio[0].segments[0].fade.unwrap().curve, AudioCurve::Exponential);
    assert_eq!(plan.segments[0].fade.unwrap().curve, AudioCurve::ConstantPower);
}

#[test]
fn bypass_channel_volume_and_panner_are_intrinsic_audio_effects() {
    let mut p = three_pieces();
    let a = clips(&p, TrackKind::Audio)[0];
    let set = |p: &mut Project, effects: Effects, edit: EffectEdit, at: i64| {
        p.apply(EditCommand::SetEffects {
            clip: a,
            effects,
            edit,
            at: SeqFrame(at),
        })
    };
    let effects = |p: &Project| p.sequence().unwrap().clip(a).unwrap().1.effects;
    gain(&mut p, &[a], GainMode::Set(-30)).unwrap();
    // 바이패스는 켜고 끄는 값이다(키프레임이 없다). 효과 컨트롤의 값은 게인을 바꾸지 않는다.
    set(
        &mut p,
        Effects {
            volume_bypass: true,
            ..Effects::default()
        },
        EffectEdit::Volume,
        0,
    )
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "볼륨 변경");
    assert!(effects(&p).volume_bypass);
    assert_eq!(effects(&p).gain, -30);
    // 채널 볼륨은 −287.5…+6dB, 밸런스는 ±100으로 맞춘다.
    let wide = Effects {
        volume_bypass: true,
        channel: (100, -5000),
        ..Effects::default()
    };
    set(&mut p, wide, EffectEdit::ChannelVolume, 0).unwrap();
    assert_eq!(p.history().last().unwrap().label, "채널 볼륨 변경");
    assert_eq!(effects(&p).channel, (60, -2875));
    set(&mut p, Effects { balance: 2000, ..wide }, EffectEdit::Panner, 0).unwrap();
    assert_eq!(p.history().last().unwrap().label, "패너 변경");
    assert_eq!(effects(&p).balance, 1000);
    // 소리 효과만 바꾼 클립은 영상으로는 그대로다.
    assert!(effects(&p).is_plain_picture());

    // 밸런스와 채널 볼륨도 키프레임을 갖고, 렌더 계획의 소리 쪽에만 들어간다.
    for property in [Property::Balance, Property::ChannelLeft] {
        p.apply(EditCommand::ToggleAnimation {
            clip: a,
            property,
            at: SeqFrame(0),
        })
        .unwrap();
    }
    set(
        &mut p,
        Effects {
            balance: -500,
            channel: (-60, -2875),
            volume_bypass: true,
            ..Effects::default()
        },
        EffectEdit::Panner,
        50,
    )
    .unwrap();
    let clip = p.sequence().unwrap().clip(a).unwrap().1.clone();
    assert_eq!(clip.keyframes.balance.len(), 2);
    assert_eq!(clip.keyframes.channel_left.len(), 2);
    assert_eq!(clip.effects_at(SeqFrame(25), fps30()).balance, 250);
    assert!(!clip.keyframes.changes_picture());
    let plan = p.render_plan().unwrap();
    let animation = &plan.animations[plan.audio[0].segments[0].animation.expect("sound keyframes")];
    assert_eq!(animation.of(Property::Balance), [(0, (1000, 0)), (50, (-500, 0))]);
    assert!(!animation.changes_picture());
    assert!(plan.segments.iter().all(|s| s.animation.is_none() && s.stack.is_none()));

    // 저장했다 열어도 같다.
    let reopened = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(reopened.sequence().unwrap().clip(a).unwrap().1, &clip);
}

#[test]
fn clip_gain_is_saved_only_when_set_and_old_files_still_load() {
    let mut p = three_pieces();
    let a = clips(&p, TrackKind::Audio);
    assert!(!p.to_json().contains("\"gain\""));
    gain(&mut p, &a[..1], GainMode::Set(-35)).unwrap();
    let reopened = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(gains(&reopened, &a), [-35, 0, 0]);
}

#[test]
fn clips_are_renamed_with_their_linked_partner() {
    let mut p = three_pieces();
    let (v, a) = (clips(&p, TrackKind::Video), clips(&p, TrackKind::Audio));
    let rename = |p: &mut Project, clips: &[ClipId], name: &str| {
        p.apply(EditCommand::RenameClips {
            clips: clips.to_vec(),
            name: name.into(),
        })
    };
    let label = |p: &Project, id: ClipId| {
        let (_, clip) = p.sequence().unwrap().clip(id).unwrap();
        clip.label(p.asset(clip.asset))
    };
    assert_eq!(label(&p, v[0]), "바다.mp4");
    // 앞뒤 공백은 뺀다. 연결된 영상과 소리가 함께 바뀐다(한 단계).
    rename(&mut p, &[v[0], a[0]], "  인터뷰 ").unwrap();
    assert_eq!(p.history().last().unwrap().label, "이름 바꾸기");
    assert_eq!(
        (label(&p, v[0]), label(&p, a[0]), label(&p, v[1])),
        ("인터뷰".into(), "인터뷰".into(), "바다.mp4".into())
    );
    // 빈 이름은 받지 않고, 같은 이름이면 작업 내역에 남지 않는다.
    let steps = p.history().len();
    assert_eq!(rename(&mut p, &[v[0]], "   "), Err(EditError::EmptyName));
    assert_eq!(rename(&mut p, &[v[0], a[0]], "인터뷰"), Err(EditError::Unchanged));
    assert_eq!(p.history().len(), steps);
    // 나누면 두 조각 모두 이름을 갖고, 저장했다 열어도 남는다.
    p.apply(EditCommand::AddEdit { at: SeqFrame(50) }).unwrap();
    let pieces = clips(&p, TrackKind::Video);
    assert_eq!(label(&p, pieces[1]), "인터뷰");
    let reopened = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(label(&reopened, pieces[1]), "인터뷰");
    p.undo();
    p.undo();
    assert_eq!(label(&p, v[0]), "바다.mp4");
}

#[test]
fn extracted_audio_is_added_to_the_project_in_one_step() {
    let mut p = three_pieces();
    let assets = p.assets().len();
    let wav = MediaInfo {
        path: PathBuf::from("/videos/바다 오디오 추출.wav"),
        kind: MediaKind::AudioOnly,
        frame_rate: FrameRate::new(48_000, 1).unwrap(),
        frame_count: 12 * 48_000,
        video: None,
        ..media("바다")
    };
    p.apply(EditCommand::ExtractAudio(vec![wav.clone()])).unwrap();
    assert_eq!(p.history().last().unwrap().label, "오디오 추출");
    assert_eq!(p.assets().len(), assets + 1);
    assert_eq!(p.assets().last().unwrap().info, wav);
    // 타임라인은 그대로다.
    assert_eq!(clips(&p, TrackKind::Audio).len(), 3);
    assert_eq!(
        p.apply(EditCommand::ExtractAudio(Vec::new())),
        Err(EditError::NothingSelected)
    );
}
