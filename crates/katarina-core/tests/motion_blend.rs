//! 모션의 기준점·비율 너비·균일 비율·깜박임 방지 필터, 불투명도의 혼합 모드, 그리고 마스크·혼합 모드가 있는
//! 클립을 렌더 계획이 겹쳐 그리는지.

use std::path::PathBuf;

use katarina_core::mask::{MaskChange, MaskEdit, MaskMode, MaskOwner, MaskPath};
use katarina_core::{
    Blend, ClipId, EditCommand, EffectEdit, Effects, MediaInfo, MediaKind, Project, Property, SeqFrame, VideoStreamInfo,
};

/// 1280×720 영상 하나를 V1에 놓은 프로젝트와 그 클립.
fn loaded() -> (Project, ClipId) {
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
        audio: None,
        notices: Vec::new(),
        timecode: None,
        synthetic: None,
        identity: None,
        image_sequence: None,
    });
    let clip = p.sequence().unwrap().video_tracks()[0].clips()[0].id;
    (p, clip)
}

fn set(p: &mut Project, clip: ClipId, effects: Effects, edit: EffectEdit, at: i64) {
    p.apply(EditCommand::SetEffects {
        clip,
        effects,
        edit,
        at: SeqFrame(at),
    })
    .unwrap();
}

fn effects_at(p: &Project, clip: ClipId, at: i64) -> Effects {
    let seq = p.sequence().unwrap();
    seq.clip(clip).unwrap().1.effects_at(SeqFrame(at), seq.frame_rate())
}

#[test]
fn old_effects_still_load_and_new_defaults_stay_out_of_the_file() {
    let old = r#"{"position":null,"scale":1000,"rotation":0,"opacity":1000,"volume":0}"#;
    let e: Effects = serde_json::from_str(old).unwrap();
    assert_eq!(e, Effects::default());
    assert!(e.uniform_scale && e.scale_width == 1000 && e.blend == Blend::Normal);
    assert_eq!(serde_json::to_string(&e).unwrap(), old);
    let moved = Effects {
        anchor: (-120, 35),
        scale_width: 1500,
        uniform_scale: false,
        anti_flicker: 25,
        blend: Blend::LinearDodge,
        ..Effects::default()
    };
    let text = serde_json::to_string(&moved).unwrap();
    assert!(text.contains(r#""blend":"LinearDodge""#) && text.contains(r#""uniform_scale":false"#));
    assert_eq!(serde_json::from_str::<Effects>(&text).unwrap(), moved);
    // 한국어 이름과 메뉴 순서(27개).
    assert_eq!(Blend::ALL.len(), 27);
    assert_eq!(
        [Blend::Normal, Blend::Multiply, Blend::Luminosity].map(Blend::name),
        ["표준", "곱하기", "광도"]
    );
    assert_eq!(
        [Property::ScaleWidth, Property::Anchor, Property::AntiFlicker].map(Property::name),
        ["비율 너비", "기준점", "깜박임 방지 필터"]
    );
}

#[test]
fn a_plain_picture_ignores_anti_flicker_and_an_unused_scale_width() {
    let plain = |e: Effects| e.is_plain_picture();
    assert!(plain(Effects {
        anti_flicker: 100,
        ..Effects::default()
    }));
    // 균일 비율이 켜져 있으면 비율 너비는 쓰이지 않는다.
    assert!(plain(Effects {
        scale_width: 300,
        ..Effects::default()
    }));
    assert!(plain(Effects {
        uniform_scale: false,
        ..Effects::default()
    }));
    assert!(!plain(Effects {
        uniform_scale: false,
        scale_width: 300,
        ..Effects::default()
    }));
    assert!(!plain(Effects {
        anchor: (10, 0),
        ..Effects::default()
    }));
    assert!(!plain(Effects {
        blend: Blend::Screen,
        ..Effects::default()
    }));
    let e = Effects {
        uniform_scale: false,
        scale: 500,
        scale_width: 2000,
        anchor: (-6400, 0),
        ..Effects::default()
    };
    assert_eq!(e.scale_xy(), (2.0, 0.5));
    assert_eq!(e.anchor_px((1280, 720)), (0.0, 360.0));
}

#[test]
fn anchor_scale_width_and_anti_flicker_take_keyframes_but_uniform_scale_and_blend_do_not() {
    let (mut p, clip) = loaded();
    for property in [Property::Anchor, Property::ScaleWidth, Property::AntiFlicker] {
        p.apply(EditCommand::ToggleAnimation {
            clip,
            property,
            at: SeqFrame(0),
        })
        .unwrap();
    }
    let later = Effects {
        anchor: (1000, -500),
        scale_width: 2000,
        anti_flicker: 80,
        uniform_scale: false,
        blend: Blend::Multiply,
        ..Effects::default()
    };
    set(&mut p, clip, later, EffectEdit::Motion, 30);
    let middle = effects_at(&p, clip, 15);
    assert_eq!(
        (middle.anchor, middle.scale_width, middle.anti_flicker),
        ((500, -250), 1500, 40)
    );
    // 균일 비율과 혼합 모드는 키프레임 없이 바뀐다.
    let fixed = &p.sequence().unwrap().clip(clip).unwrap().1.effects;
    assert!(!fixed.uniform_scale && fixed.blend == Blend::Multiply);
    let keys = &p.sequence().unwrap().clip(clip).unwrap().1.keyframes;
    assert_eq!(
        (keys.anchor.len(), keys.scale_width.len(), keys.anti_flicker.len()),
        (2, 2, 2)
    );
    // 깜박임 방지 필터만 바뀌어서는 그림이 바뀌지 않는다(렌더 계획의 키프레임에 들지 않는다).
    assert!(keys.changes_picture());
    let (mut q, other) = loaded();
    q.apply(EditCommand::ToggleAnimation {
        clip: other,
        property: Property::AntiFlicker,
        at: SeqFrame(0),
    })
    .unwrap();
    assert!(!q.sequence().unwrap().clip(other).unwrap().1.keyframes.changes_picture());
    let plan = q.render_plan().unwrap();
    assert!(plan.stacks.is_empty() && plan.animations.is_empty());
    // 범위 밖은 맞춘다.
    set(
        &mut q,
        other,
        Effects {
            anti_flicker: 500,
            ..Effects::default()
        },
        EffectEdit::Motion,
        0,
    );
    assert_eq!(effects_at(&q, other, 0).anti_flicker, 100);
}

fn mask(p: &mut Project, clip: ClipId, edit: MaskEdit) {
    p.apply(EditCommand::Mask {
        clip,
        owner: MaskOwner::Opacity,
        edit,
        at: SeqFrame(0),
    })
    .unwrap();
}

#[test]
fn masked_and_blended_clips_are_layered_and_never_cover() {
    let (mut p, clip) = loaded();
    assert!(p.render_plan().unwrap().stacks.is_empty());
    // 마스크 하나: 혼자여도 겹쳐 그리고(화면을 다 가리지 않는다) 층이 마스크 목록을 가리킨다.
    mask(
        &mut p,
        clip,
        MaskEdit::Create {
            path: MaskPath::ellipse((640.0, 360.0), (144.0, 144.0)),
        },
    );
    let plan = p.render_plan().unwrap();
    let stack = &plan.stacks[plan.segments[0].stack.unwrap()];
    assert!(!stack.covered);
    assert_eq!(stack.masks.len(), 1);
    assert_eq!(stack.layers[0].masks, Some(0));
    // 모드가 없음뿐이면 마스크가 없는 것과 같다.
    let uid = p.sequence().unwrap().clip(clip).unwrap().1.masks[0].uid;
    mask(
        &mut p,
        clip,
        MaskEdit::Change {
            mask: uid,
            change: MaskChange::Mode(MaskMode::None),
        },
    );
    let plan = p.render_plan().unwrap();
    assert!(plan.stacks.is_empty() && plan.segments[0].stack.is_none());
    // 혼합 모드가 보통이 아니면 겹쳐 그린다.
    set(
        &mut p,
        clip,
        Effects {
            blend: Blend::Screen,
            ..Effects::default()
        },
        EffectEdit::Opacity,
        0,
    );
    let plan = p.render_plan().unwrap();
    let stack = &plan.stacks[plan.segments[0].stack.unwrap()];
    assert!(!stack.covered && stack.masks.is_empty());
    assert_eq!(stack.layers[0].effects.blend, Blend::Screen);
}

#[test]
fn mask_keyframes_move_ease_and_delete_like_other_lanes() {
    use katarina_core::keyframe::Interp;
    use katarina_core::keyframe_edit::{KeyRef, KeyTarget};
    use katarina_core::mask::MaskParam;
    let (mut p, clip) = loaded();
    mask(
        &mut p,
        clip,
        MaskEdit::Create {
            path: MaskPath::rect(0.0, 0.0, 100.0, 100.0),
        },
    );
    let uid = p.sequence().unwrap().clip(clip).unwrap().1.masks[0].uid;
    let rate = p.sequence().unwrap().frame_rate();
    for param in [MaskParam::Path, MaskParam::Feather] {
        mask(&mut p, clip, MaskEdit::ToggleAnimation { mask: uid, param });
        p.apply(EditCommand::Mask {
            clip,
            owner: MaskOwner::Opacity,
            edit: MaskEdit::ToggleKeyframe { mask: uid, param },
            at: SeqFrame(20),
        })
        .unwrap();
    }
    let key = |param, frame| KeyRef {
        clip,
        target: KeyTarget::Mask { mask: uid, param },
        at: rate.frame_to_tick(frame),
    };
    // 옮기기(두 줄 함께), 보간 바꾸기.
    p.apply(EditCommand::MoveKeyframes {
        keys: vec![key(MaskParam::Path, 20), key(MaskParam::Feather, 20)],
        delta: 10,
    })
    .unwrap();
    p.apply(EditCommand::SetInterpolation {
        keys: vec![key(MaskParam::Path, 0)],
        interp: Interp::Hold,
    })
    .unwrap();
    let m = p.sequence().unwrap().clip(clip).unwrap().1.masks[0].clone();
    assert_eq!(m.path_keys[1].at, rate.frame_to_tick(30));
    assert_eq!(m.feather_keys[1].at, rate.frame_to_tick(30));
    assert_eq!(m.path_keys[0].interp, Interp::Hold);
    // 페더 키프레임의 값 고치기, 마지막 키프레임을 지우면 그 값이 남는다.
    p.apply(EditCommand::SetKeyframe {
        key: key(MaskParam::Feather, 30),
        change: katarina_core::keyframe_edit::KeyChange {
            value: Some((250, 0)),
            ..Default::default()
        },
    })
    .unwrap();
    for at in [0, 30] {
        p.apply(EditCommand::DeleteKeyframe {
            key: key(MaskParam::Feather, at),
        })
        .unwrap();
    }
    let m = p.sequence().unwrap().clip(clip).unwrap().1.masks[0].clone();
    assert!(m.feather_keys.is_empty());
    assert_eq!(m.feather, 250);
    // 마스크 패스의 값은 키프레임 영역에서 고치지 않는다.
    assert!(
        p.apply(EditCommand::SetKeyframe {
            key: key(MaskParam::Path, 30),
            change: katarina_core::keyframe_edit::KeyChange {
                value: Some((1, 1)),
                ..Default::default()
            },
        })
        .is_err()
    );
}
