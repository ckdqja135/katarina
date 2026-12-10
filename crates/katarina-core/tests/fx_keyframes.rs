//! 클립 효과 매개변수의 키프레임: 시계, ◆, 재생 헤드의 값 바꾸기, 재설정, 키프레임 편집, 보간, 저장(FilmCraft와
//! 같은 규칙).

use std::path::PathBuf;

use katarina_core::keyframe::Interp;
use katarina_core::keyframe_edit::{KeyChange, KeyRef, KeyTarget};
use katarina_core::{
    AudioStreamInfo, ClipId, EditCommand, EditError, Fx, FxKind, MediaInfo, MediaKind, Project, SeqFrame, Tick,
    VideoStreamInfo,
};

/// 30fps 영상 하나를 놓고 V1 클립(오디오 효과면 A1 클립)에 `kind` 효과를 건 프로젝트.
fn with(kind: FxKind) -> (Project, ClipId) {
    let mut p = Project::new();
    p.load_media(MediaInfo {
        path: PathBuf::from("/videos/screen.mp4"),
        kind: MediaKind::Movie,
        frame_rate: katarina_core::FrameRate::new(30, 1).unwrap(),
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
    let seq = p.sequence().unwrap();
    let track = match kind.track() {
        katarina_core::TrackKind::Video => &seq.video_tracks()[0],
        katarina_core::TrackKind::Audio => &seq.audio_tracks()[0],
    };
    let clip = track.clips()[0].id;
    p.apply(EditCommand::ApplyFx {
        clips: vec![clip],
        kind,
    })
    .unwrap();
    (p, clip)
}

fn fx(p: &Project, clip: ClipId) -> Fx {
    p.sequence().unwrap().clip(clip).unwrap().1.fx[0].clone()
}

/// 시퀀스 프레임의 원본 시각(30fps라 프레임 수 × 1/30초).
fn tick(p: &Project, clip: ClipId, frame: i64) -> Tick {
    let seq = p.sequence().unwrap();
    seq.clip(clip).unwrap().1.key_time(SeqFrame(frame), seq.frame_rate())
}

/// 효과 컨트롤처럼 재생 헤드의 값들 가운데 `param`만 `value`로 바꿔 보낸다.
fn set(p: &mut Project, clip: ClipId, frame: i64, param: usize, value: i32) -> Result<(), EditError> {
    let mut values = fx(p, clip).at(tick(p, clip, frame)).values;
    values[param] = value;
    p.apply(EditCommand::SetFx {
        clip,
        index: 0,
        values,
        reset: false,
        at: SeqFrame(frame),
    })
}

fn toggle(p: &mut Project, clip: ClipId, param: usize, frame: i64) -> Result<(), EditError> {
    p.apply(EditCommand::ToggleFxAnimation {
        clip,
        index: 0,
        param,
        at: SeqFrame(frame),
    })
}

#[test]
fn the_stopwatch_records_values_at_the_playhead_and_turning_it_off_keeps_the_value_there() {
    let (mut p, clip) = with(FxKind::GaussianBlur);
    // 정지 값을 바꾸면 고정 값이 바뀐다.
    set(&mut p, clip, 0, 0, 50).unwrap();
    assert_eq!(fx(&p, clip).value(0), 50);
    // 시계를 켜면 재생 헤드에 지금 값으로 선형 키프레임 하나.
    toggle(&mut p, clip, 0, 10).unwrap();
    let keys = fx(&p, clip).keys[&0].clone();
    assert_eq!(keys.len(), 1);
    assert_eq!(
        (keys[0].at, keys[0].value, keys[0].interp),
        (tick(&p, clip, 10), (50, 0), Interp::Linear)
    );
    // 다른 자리에서 값을 바꾸면 키프레임이 생기고, 고정 값은 그대로다.
    set(&mut p, clip, 40, 0, 350).unwrap();
    let f = fx(&p, clip);
    assert_eq!(f.keys[&0].len(), 2);
    assert_eq!(f.value(0), 50);
    // 사이는 선형, 앞뒤는 끝 값.
    assert_eq!(f.value_at(0, tick(&p, clip, 25)), 200);
    assert_eq!(f.value_at(0, tick(&p, clip, 0)), 50);
    assert_eq!(f.value_at(0, tick(&p, clip, 90)), 350);
    // 같은 자리에서 바꾸면 그 키프레임을 고친다.
    set(&mut p, clip, 40, 0, 300).unwrap();
    assert_eq!(fx(&p, clip).keys[&0][1].value, (300, 0));
    // 시계를 끄면 재생 헤드의 값이 남고 키프레임이 모두 지워진다.
    toggle(&mut p, clip, 0, 25).unwrap();
    let f = fx(&p, clip);
    assert!(f.keys.is_empty());
    assert_eq!(f.value(0), 175);
    // 되돌리면 키프레임이 돌아온다.
    p.undo();
    assert_eq!(fx(&p, clip).keys[&0].len(), 2);
}

#[test]
fn the_diamond_adds_and_removes_keys_and_removing_the_last_turns_the_stopwatch_off() {
    let (mut p, clip) = with(FxKind::GaussianBlur);
    let diamond = |p: &mut Project, frame: i64| {
        p.apply(EditCommand::ToggleFxKeyframe {
            clip,
            index: 0,
            param: 0,
            at: SeqFrame(frame),
        })
    };
    // 시계가 꺼져 있으면 ◆는 할 일이 없다.
    assert_eq!(diamond(&mut p, 0), Err(EditError::NotAnimated));
    toggle(&mut p, clip, 0, 0).unwrap();
    set(&mut p, clip, 30, 0, 300).unwrap();
    // 사이에 지금 값으로 선형 키프레임을 넣는다(앞 키프레임이 베지어여도).
    p.apply(EditCommand::SetInterpolation {
        keys: vec![KeyRef {
            clip,
            target: KeyTarget::Fx { index: 0, param: 0 },
            at: tick(&p, clip, 0),
        }],
        interp: Interp::Bezier,
    })
    .unwrap();
    let middle = fx(&p, clip).value_at(0, tick(&p, clip, 15));
    diamond(&mut p, 15).unwrap();
    let keys = fx(&p, clip).keys[&0].clone();
    assert_eq!(keys.len(), 3);
    assert_eq!((keys[1].value.0, keys[1].interp), (middle, Interp::Linear));
    // 지우기.
    diamond(&mut p, 15).unwrap();
    diamond(&mut p, 0).unwrap();
    assert_eq!(fx(&p, clip).keys[&0].len(), 1);
    // 마지막 것을 지우면 그 값이 남고 시계가 꺼진다.
    diamond(&mut p, 30).unwrap();
    let f = fx(&p, clip);
    assert!(!f.is_animated(0));
    assert_eq!(f.value(0), 300);
}

#[test]
fn reset_keeps_keys_and_sets_the_default_at_the_playhead() {
    let (mut p, clip) = with(FxKind::BrightnessContrast);
    toggle(&mut p, clip, 0, 0).unwrap();
    set(&mut p, clip, 0, 0, 400).unwrap();
    set(&mut p, clip, 20, 1, 300).unwrap();
    assert!(!fx(&p, clip).is_default());
    p.apply(EditCommand::SetFx {
        clip,
        index: 0,
        values: Fx::new(FxKind::BrightnessContrast).values,
        reset: true,
        at: SeqFrame(20),
    })
    .unwrap();
    let f = fx(&p, clip);
    // 밝기(시계가 켜짐)는 키프레임이 남고 20번째 프레임에 기본값 0, 대비(정지)는 기본값.
    assert_eq!(f.keys[&0].len(), 2);
    assert_eq!(f.value_at(0, tick(&p, clip, 0)), 400);
    assert_eq!(f.value_at(0, tick(&p, clip, 20)), 0);
    assert_eq!(f.value(1), 0);
}

#[test]
fn hold_check_boxes_and_colours_interpolate_like_filmcraft() {
    let (mut p, clip) = with(FxKind::Tint);
    toggle(&mut p, clip, 1, 0).unwrap();
    set(&mut p, clip, 0, 1, 0x00_0000).unwrap();
    set(&mut p, clip, 10, 1, 0xFF_80_40).unwrap();
    // 색은 채널마다 섞는다.
    assert_eq!(fx(&p, clip).value_at(1, tick(&p, clip, 5)), 0x80_40_20);
    // 홀드면 다음 키프레임까지 앞 값.
    p.apply(EditCommand::SetInterpolation {
        keys: vec![KeyRef {
            clip,
            target: KeyTarget::Fx { index: 0, param: 1 },
            at: tick(&p, clip, 0),
        }],
        interp: Interp::Hold,
    })
    .unwrap();
    let f = fx(&p, clip);
    assert_eq!(f.value_at(1, tick(&p, clip, 9)), 0);
    assert_eq!(f.value_at(1, tick(&p, clip, 10)), 0xFF_80_40);
    // 고정한 효과에는 키프레임이 없다.
    let frozen = f.at(tick(&p, clip, 5));
    assert!(frozen.keys.is_empty());
    assert_eq!(frozen.value(1), 0);

    // 음소거의 확인란은 움직일 수 있고, 사이에서는 앞 값이다.
    let (mut p, audio) = with(FxKind::Mute);
    toggle(&mut p, audio, 0, 0).unwrap();
    set(&mut p, audio, 20, 0, 1).unwrap();
    let f = fx(&p, audio);
    assert_eq!(f.value_at(0, tick(&p, audio, 19)), 0);
    assert_eq!(f.value_at(0, tick(&p, audio, 20)), 1);
}

#[test]
fn only_parameters_the_renderer_follows_take_a_stopwatch() {
    let (mut p, clip) = with(FxKind::GaussianBlur);
    // 흐림 방향(선택)은 움직일 수 없다(FilmCraft와 같다).
    assert!(FxKind::GaussianBlur.animates(0));
    assert!(!FxKind::GaussianBlur.animates(1));
    assert_eq!(toggle(&mut p, clip, 1, 0), Err(EditError::NoEffect));
    // 렌더가 따르는 매개변수는 모두 숫자·색이거나 음소거의 확인란이다.
    for kind in FxKind::ALL {
        for (i, param) in kind.params().iter().enumerate() {
            if kind.animates(i) {
                let ok = matches!(
                    param.form,
                    katarina_core::Form::Number { .. } | katarina_core::Form::Color
                ) || (kind == FxKind::Mute && param.form == katarina_core::Form::Check);
                assert!(ok, "{kind:?} {}", param.name);
            }
        }
    }
}

#[test]
fn key_edits_work_on_effect_keys() {
    let (mut p, clip) = with(FxKind::GaussianBlur);
    toggle(&mut p, clip, 0, 0).unwrap();
    set(&mut p, clip, 30, 0, 300).unwrap();
    let key = |p: &Project, frame: i64| KeyRef {
        clip,
        target: KeyTarget::Fx { index: 0, param: 0 },
        at: tick(p, clip, frame),
    };
    // 옮기기.
    p.apply(EditCommand::MoveKeyframes {
        keys: vec![key(&p, 30)],
        delta: 10,
    })
    .unwrap();
    assert_eq!(fx(&p, clip).keys[&0][1].at, tick(&p, clip, 40));
    // 값과 영향 고치기.
    p.apply(EditCommand::SetKeyframe {
        key: key(&p, 40),
        change: KeyChange {
            value: Some((500, 0)),
            in_influence: Some(800),
            ..KeyChange::default()
        },
    })
    .unwrap();
    let k = fx(&p, clip).keys[&0][1];
    assert_eq!((k.value, k.in_influence), ((500, 0), 800));
    // 지우기: 마지막이면 그 값이 고정 값으로 남는다.
    p.apply(EditCommand::DeleteKeyframe { key: key(&p, 0) }).unwrap();
    p.apply(EditCommand::DeleteKeyframe { key: key(&p, 40) }).unwrap();
    let f = fx(&p, clip);
    assert!(f.keys.is_empty());
    assert_eq!(f.value(0), 500);
}

#[test]
fn keyed_effects_save_and_old_effects_load_without_keys() {
    let (mut p, clip) = with(FxKind::GaussianBlur);
    toggle(&mut p, clip, 0, 0).unwrap();
    set(&mut p, clip, 30, 0, 300).unwrap();
    let f = fx(&p, clip);
    let text = serde_json::to_string(&f).unwrap();
    assert!(text.contains("\"keys\""));
    assert_eq!(serde_json::from_str::<Fx>(&text).unwrap(), f);
    // 키프레임이 없는 효과는 전과 같이 저장되고 읽힌다.
    let plain = Fx::new(FxKind::GaussianBlur);
    let text = serde_json::to_string(&plain).unwrap();
    assert!(!text.contains("keys"));
    let old: Fx = serde_json::from_str(r#"{"kind":"GaussianBlur","values":[50,0,0]}"#).unwrap();
    assert!(old.keys.is_empty());
    assert_eq!(old.value(0), 50);
    // 키프레임 자리의 값이 그림 밖을 투명하게 하면 화면을 덮지 않는다(정지 값이 0이어도).
    assert!(plain.keeps_cover());
    assert!(!f.keeps_cover());
}

#[test]
fn copied_keys_paste_at_the_playhead_with_their_spacing_and_cover_keys_there() {
    let (mut p, clip) = with(FxKind::GaussianBlur);
    toggle(&mut p, clip, 0, 10).unwrap();
    set(&mut p, clip, 40, 0, 300).unwrap();
    let blur = KeyTarget::Fx { index: 0, param: 0 };
    let key = |p: &Project, clip: ClipId, frame: i64| KeyRef {
        clip,
        target: blur,
        at: tick(p, clip, frame),
    };
    // (시퀀스 프레임, 값)들.
    let keys = |p: &Project, clip: ClipId| -> Vec<(i64, i32)> {
        let seq = p.sequence().unwrap();
        let c = seq.clip(clip).unwrap().1;
        c.fx[0].keys[&0]
            .iter()
            .map(|k| (c.key_frame(k.at, seq.frame_rate()).0, k.value.0))
            .collect()
    };
    let start = keys(&p, clip)[0].1;
    let board = p
        .sequence()
        .unwrap()
        .copy_keyframes(&[key(&p, clip, 10), key(&p, clip, 40)]);
    let paste = |p: &mut Project, clips: Vec<ClipId>, at: i64| {
        p.apply(EditCommand::PasteKeyframes {
            clips,
            keys: board.clone(),
            at: SeqFrame(at),
        })
    };

    // 가장 앞 키프레임이 재생 헤드에, 나머지는 같은 간격으로.
    paste(&mut p, vec![clip], 100).unwrap();
    assert_eq!(p.history().last().unwrap().label, "키프레임 붙여넣기");
    assert_eq!(keys(&p, clip), [(10, start), (40, 300), (100, start), (130, 300)]);
    // 그 자리에 있던 키프레임은 덮인다.
    paste(&mut p, vec![clip], 40).unwrap();
    assert_eq!(
        keys(&p, clip),
        [(10, start), (40, start), (70, 300), (100, start), (130, 300)]
    );

    // 다른 클립의 같은 효과에도 붙는다(나눈 뒤쪽 클립).
    p.apply(EditCommand::AddEdit { at: SeqFrame(200) }).unwrap();
    let seq = p.sequence().unwrap();
    let right = seq.video_tracks()[0].clips()[1].id;
    paste(&mut p, vec![right], 250).unwrap();
    assert!(keys(&p, right).ends_with(&[(250, start), (280, 300)]));

    // 소리 클립에는 영상 효과의 키프레임을 붙일 곳이 없다.
    let audio = p.sequence().unwrap().audio_tracks()[0].clips()[0].id;
    assert_eq!(paste(&mut p, vec![audio], 0), Err(EditError::NoKeyframeTarget));

    // 고른 키프레임들을 한 번에 지운다.
    p.apply(EditCommand::DeleteKeyframes {
        keys: vec![key(&p, clip, 70), key(&p, clip, 100)],
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "키프레임 지우기");
    assert_eq!(keys(&p, clip), [(10, start), (40, start), (130, 300)]);
}
