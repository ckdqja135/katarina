//! 불투명도의 마스크: 편집 명령, 작업 내역 이름, 재생 헤드의 키프레임, 프로젝트 파일.

use std::path::PathBuf;

use katarina_core::mask::{MaskChange, MaskEdit, MaskMode, MaskOwner, MaskParam, MaskPath};
use katarina_core::{
    AudioStreamInfo, ClipId, EditCommand, EditError, MediaInfo, MediaKind, Project, SeqFrame, Tick, TrackChange,
    VideoStreamInfo,
};

/// 1280×720 영상 하나를 V1·A1에 놓은 프로젝트와 V1의 클립.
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
    let clip = p.sequence().unwrap().video_tracks()[0].clips()[0].id;
    (p, clip)
}

fn mask(p: &mut Project, clip: ClipId, edit: MaskEdit, at: i64) -> Result<(), EditError> {
    p.apply(EditCommand::Mask {
        clip,
        owner: MaskOwner::Opacity,
        edit,
        at: SeqFrame(at),
    })
}

fn masks(p: &Project, clip: ClipId) -> Vec<katarina_core::mask::Mask> {
    p.sequence().unwrap().clip(clip).unwrap().1.masks.clone()
}

#[test]
fn mask_edits_are_undo_steps_with_korean_names() {
    let (mut p, clip) = loaded();
    // 기본 타원: 원본 가운데, 반지름 0.2 × 짧은 변.
    let ellipse = MaskPath::ellipse((640.0, 360.0), (144.0, 144.0));
    mask(&mut p, clip, MaskEdit::Create { path: ellipse }, 0).unwrap();
    let uid = masks(&p, clip)[0].uid;
    mask(
        &mut p,
        clip,
        MaskEdit::Change {
            mask: uid,
            change: MaskChange::Mode(MaskMode::Subtract),
        },
        0,
    )
    .unwrap();
    mask(
        &mut p,
        clip,
        MaskEdit::SetValue {
            mask: uid,
            param: MaskParam::Feather,
            value: 255,
        },
        0,
    )
    .unwrap();
    mask(
        &mut p,
        clip,
        MaskEdit::Translate {
            mask: uid,
            delta: (100, 0),
        },
        0,
    )
    .unwrap();
    let names: Vec<&str> = p.history().iter().map(|h| h.label).collect();
    assert_eq!(
        names[names.len() - 4..],
        ["마스크 만들기", "마스크 변경", "효과 매개변수 변경", "마스크 이동"]
    );
    let m = &masks(&p, clip)[0];
    assert_eq!(
        (m.name.as_str(), m.mode, m.feather),
        ("마스크 (1)", MaskMode::Subtract, 255)
    );
    // 같은 값은 단계가 되지 않는다.
    assert_eq!(
        mask(
            &mut p,
            clip,
            MaskEdit::SetValue {
                mask: uid,
                param: MaskParam::Feather,
                value: 255
            },
            0
        ),
        Err(EditError::Unchanged)
    );
    p.undo();
    p.undo();
    p.undo();
    p.undo();
    assert!(masks(&p, clip).is_empty());
}

#[test]
fn values_changed_at_the_playhead_key_in_source_time() {
    let (mut p, clip) = loaded();
    mask(
        &mut p,
        clip,
        MaskEdit::Create {
            path: MaskPath::rect(0.0, 0.0, 100.0, 100.0),
        },
        0,
    )
    .unwrap();
    let toggle = MaskEdit::ToggleAnimation {
        mask: 1,
        param: MaskParam::Opacity,
    };
    mask(&mut p, clip, toggle, 30).unwrap();
    let set = MaskEdit::SetValue {
        mask: 1,
        param: MaskParam::Opacity,
        value: 0,
    };
    mask(&mut p, clip, set, 90).unwrap();
    let m = &masks(&p, clip)[0];
    let rate = p.sequence().unwrap().frame_rate();
    let (one, three) = (rate.frame_to_tick(30), rate.frame_to_tick(90));
    assert_eq!(m.opacity_keys.iter().map(|k| k.at).collect::<Vec<_>>(), [one, three]);
    assert_eq!(m.value_at(MaskParam::Opacity, Tick((one.0 + three.0) / 2)), 500.0);
}

#[test]
fn audio_clips_locked_tracks_and_effect_owners_are_refused() {
    let (mut p, clip) = loaded();
    let seq = p.sequence().unwrap();
    let sound = seq.audio_tracks()[0].clips()[0].id;
    let track = seq.video_tracks()[0].id;
    let create = || MaskEdit::Create {
        path: MaskPath::rect(0.0, 0.0, 10.0, 10.0),
    };
    assert_eq!(mask(&mut p, sound, create(), 0), Err(EditError::NoClipForEffect));
    let on_fx = p.apply(EditCommand::Mask {
        clip,
        owner: MaskOwner::Fx(0),
        edit: create(),
        at: SeqFrame(0),
    });
    assert_eq!(on_fx, Err(EditError::NoEffect));
    p.apply(EditCommand::Track {
        track,
        change: TrackChange::Lock(true),
    })
    .unwrap();
    assert_eq!(mask(&mut p, clip, create(), 0), Err(EditError::TrackLocked(track)));
}

#[test]
fn projects_without_masks_save_as_before_and_masks_round_trip() {
    let (mut p, clip) = loaded();
    let before = p.to_json();
    assert!(!before.contains("masks"));
    mask(
        &mut p,
        clip,
        MaskEdit::Create {
            path: MaskPath::ellipse((10.0, 10.0), (5.0, 4.0)),
        },
        0,
    )
    .unwrap();
    let saved = p.to_json();
    assert!(saved.contains("\"masks\""));
    let back = Project::from_json(&saved).unwrap();
    assert_eq!(masks(&back, clip), masks(&p, clip));
    // 마스크가 없던 때의 파일도 그대로 열린다.
    let old = Project::from_json(&before).unwrap();
    assert!(masks(&old, clip).is_empty());
    assert_eq!(old.to_json(), before);
}
