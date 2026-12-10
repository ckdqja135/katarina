//! 클립 ▸ 리믹스(FilmCraft `crates/engine/src/remix.rs`): 길이를 바꾸고 되돌리기, 겹침 거부, 나눈 조각과 속도를
//! 바꾼 클립의 재생 계획.

use std::path::PathBuf;

use katarina_core::{
    AudioStreamInfo, ClipId, EditCommand, EditError, FrameRate, MediaInfo, MediaKind, Project, Remix, RemixPiece,
    SeqFrame, TICKS_PER_SECOND, Tick, VideoStreamInfo,
};

fn seconds(s: f64) -> Tick {
    Tick((s * TICKS_PER_SECOND as f64) as i64)
}

/// 60초 동영상(30fps, 스테레오 소리).
fn movie() -> MediaInfo {
    MediaInfo {
        path: PathBuf::from("/music/song.mov"),
        kind: MediaKind::Movie,
        frame_rate: FrameRate::new(30, 1).unwrap(),
        frame_count: 1800,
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

fn audio_clip(project: &Project) -> ClipId {
    project.sequence().unwrap().audio_tracks()[0].clips()[0].id
}

/// 20초 리믹스: 인트로 0–8초, 그다음 48–60초.
fn twenty_seconds(project: &Project) -> Remix {
    let clip = project.sequence().unwrap().clip(audio_clip(project)).unwrap().1;
    Remix {
        target: seconds(20.0),
        segments: 50,
        variations: 50,
        original: clip.frames,
        anchor: clip.source_in,
        xfade: seconds(0.02),
        pieces: vec![
            RemixPiece {
                src: seconds(0.0),
                len: seconds(8.0),
            },
            RemixPiece {
                src: seconds(48.0),
                len: seconds(12.0),
            },
        ],
    }
}

fn frames(project: &Project) -> i64 {
    project.sequence().unwrap().clip(audio_clip(project)).unwrap().1.frames
}

#[test]
fn remixing_sets_the_length_and_reverting_restores_it() {
    let mut project = Project::new();
    project.load_media(movie());
    let id = audio_clip(&project);
    let remix = twenty_seconds(&project);
    project
        .apply(EditCommand::Remix {
            clip: id,
            remix: Some(remix.clone()),
        })
        .unwrap();
    assert_eq!(frames(&project), 600);
    let plan = project.render_plan().unwrap();
    assert_eq!(plan.remixes, vec![remix.clone()]);
    let lane: Vec<_> = plan.audio[0].segments.iter().filter(|s| !s.is_gap()).collect();
    assert_eq!(lane.len(), 1);
    assert_eq!((lane[0].src_in.0, lane[0].src_out.0, lane[0].remix), (0, 600, Some(0)));
    // 영상 클립은 그대로이고 리믹스는 소리에만 있다.
    assert!(plan.segments.iter().all(|s| s.remix.is_none()));

    project.apply(EditCommand::Remix { clip: id, remix: None }).unwrap();
    assert_eq!(frames(&project), 1800);
    assert!(project.render_plan().unwrap().remixes.is_empty());
    assert_eq!(
        project.apply(EditCommand::Remix { clip: id, remix: None }),
        Err(EditError::NotRemixed)
    );
    assert_eq!(project.undo(), Some("리믹스 되돌리기"));
    assert_eq!(frames(&project), 600);
}

#[test]
fn remixing_refuses_overlaps_and_video_clips() {
    let mut project = Project::new();
    project.load_media(movie());
    project.apply(EditCommand::AddEdit { at: SeqFrame(300) }).unwrap();
    let id = audio_clip(&project);
    let remix = twenty_seconds(&project);
    assert_eq!(
        project.apply(EditCommand::Remix {
            clip: id,
            remix: Some(remix.clone()),
        }),
        Err(EditError::NoRoomToRemix)
    );
    let video = project.sequence().unwrap().video_tracks()[0].clips()[0].id;
    assert_eq!(
        project.apply(EditCommand::Remix {
            clip: video,
            remix: Some(remix),
        }),
        Err(EditError::NoAudio)
    );
}

#[test]
fn split_halves_play_on_and_a_new_speed_pauses_the_remix() {
    let mut project = Project::new();
    project.load_media(movie());
    let id = audio_clip(&project);
    project
        .apply(EditCommand::Remix {
            clip: id,
            remix: Some(twenty_seconds(&project)),
        })
        .unwrap();
    // 나눈 두 조각은 같은 리믹스를 이어 읽어 한 구간이 된다.
    project.apply(EditCommand::AddEdit { at: SeqFrame(200) }).unwrap();
    let track = &project.sequence().unwrap().audio_tracks()[0];
    assert_eq!(track.clips().len(), 2);
    assert!(track.clips().iter().all(|c| c.remix.is_some()));
    let plan = project.render_plan().unwrap();
    let lane: Vec<_> = plan.audio[0].segments.iter().filter(|s| !s.is_gap()).collect();
    assert_eq!(lane.len(), 1, "{lane:?}");
    assert_eq!((lane[0].src_out.0 - lane[0].src_in.0, lane[0].remix), (600, Some(0)));

    // 속도를 바꾼 클립은 원본을 그대로 읽는다(리믹스는 남아 되돌릴 수 있다).
    project
        .apply(EditCommand::SetSpeed {
            clips: vec![id],
            speed: 20_000,
            reverse: false,
            maintain_pitch: false,
            ripple: false,
            duration: None,
        })
        .unwrap();
    let plan = project.render_plan().unwrap();
    let first = plan.audio[0].segments.iter().find(|s| !s.is_gap()).unwrap();
    assert_eq!((first.remix, first.timing.is_some()), (None, true));
    assert!(project.sequence().unwrap().clip(id).unwrap().1.remix.is_some());
}

#[test]
fn a_remix_longer_than_its_file_trims_within_the_remix() {
    let mut project = Project::new();
    project.load_media(movie());
    let id = audio_clip(&project);
    // 90초: 60초 전체 뒤에 30–60초를 한 번 더.
    let mut remix = twenty_seconds(&project);
    remix.target = seconds(90.0);
    remix.pieces = vec![
        RemixPiece {
            src: seconds(0.0),
            len: seconds(60.0),
        },
        RemixPiece {
            src: seconds(30.0),
            len: seconds(30.0),
        },
    ];
    project
        .apply(EditCommand::Remix {
            clip: id,
            remix: Some(remix),
        })
        .unwrap();
    assert_eq!(frames(&project), 2700);
    let trim = |delta: i64| EditCommand::Trim {
        clip: id,
        edge: katarina_core::Edge::Out,
        delta,
        ripple: false,
        linked: false,
    };
    project.apply(trim(-300)).unwrap();
    assert_eq!(frames(&project), 2400);
    assert_eq!(project.apply(trim(301)), Err(EditError::OutOfSource(id)));
    project.apply(trim(300)).unwrap();
    assert_eq!(frames(&project), 2700);
}
