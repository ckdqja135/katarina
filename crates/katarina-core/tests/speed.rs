//! 속도/지속 시간(속도, 역방향, 리플, 길이로 맞추기), 속도가 바뀐 클립의 편집, 프레임 고정, 프레임에
//! 맞춤·채우기.

use std::path::PathBuf;

use katarina_core::{
    AudioStreamInfo, ClipId, Edge, EditCommand, EditError, Effects, FrameRate, MediaInfo, MediaKind, Project, SeqFrame,
    VideoStreamInfo,
};

fn fps30() -> FrameRate {
    FrameRate::new(30, 1).unwrap()
}

/// 12초(360프레임) 1280×720 영상 하나를 V1·A1에 놓은 프로젝트.
fn loaded() -> Project {
    let info = MediaInfo {
        path: PathBuf::from("/videos/바다.mp4"),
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
    };
    let mut p = Project::new();
    p.load_media(info);
    p
}

fn clips_on(p: &Project, name: &str) -> Vec<(i64, i64, ClipId)> {
    let seq = p.sequence().unwrap();
    seq.tracks()
        .find(|t| t.name == name)
        .unwrap()
        .clips()
        .iter()
        .map(|c| (c.start.0, c.end().0, c.id))
        .collect()
}

fn v1(p: &Project) -> ClipId {
    clips_on(p, "V1")[0].2
}

/// 시퀀스 위치 `at`에 보이는 원본 프레임.
fn shows(p: &Project, clip: ClipId, at: i64) -> i64 {
    let c = p.sequence().unwrap().clip(clip).unwrap().1.clone();
    fps30().tick_to_frame(c.source_at(SeqFrame(at), fps30()))
}

fn speed(p: &mut Project, clip: ClipId, percent: u32, reverse: bool, ripple: bool) -> Result<(), EditError> {
    p.apply(EditCommand::SetSpeed {
        clips: vec![clip],
        speed: percent * 100,
        reverse,
        maintain_pitch: false,
        ripple,
        duration: None,
    })
}

#[test]
fn speed_changes_the_clip_length_and_where_the_source_is_read() {
    let mut p = loaded();
    let clip = v1(&p);
    // 200%: 같은 원본 360프레임을 180프레임에 보인다. 연결된 소리도 함께.
    speed(&mut p, clip, 200, false, false).unwrap();
    assert_eq!(p.history().last().unwrap().label, "속도/지속 시간");
    assert_eq!(clips_on(&p, "V1")[0].1, 180);
    assert_eq!(clips_on(&p, "A1")[0].1, 180);
    assert_eq!(
        (shows(&p, clip, 0), shows(&p, clip, 90), shows(&p, clip, 179)),
        (0, 180, 358)
    );
    let label = p.sequence().unwrap().clip(clip).unwrap().1.speed_label();
    assert_eq!(label.as_deref(), Some("[200%]"));
    // 50%: 720프레임으로 늘어난다(뒤에 클립이 없다).
    speed(&mut p, clip, 50, false, false).unwrap();
    assert_eq!(clips_on(&p, "V1")[0].1, 720);
    assert_eq!(shows(&p, clip, 100), 50);
    // 역방향: 처음에 원본 끝, 끝에 원본 처음.
    speed(&mut p, clip, 100, true, false).unwrap();
    assert_eq!(clips_on(&p, "V1")[0].1, 360);
    assert_eq!((shows(&p, clip, 0), shows(&p, clip, 359)), (359, 0));
    let label = p.sequence().unwrap().clip(clip).unwrap().1.speed_label();
    assert_eq!(label.as_deref(), Some("[-100%]"));
    // 길이로 맞추기: 240프레임이면 150%.
    p.apply(EditCommand::SetSpeed {
        clips: vec![clip],
        speed: 10_000,
        reverse: false,
        maintain_pitch: true,
        ripple: false,
        duration: Some(240),
    })
    .unwrap();
    let c = p.sequence().unwrap().clip(clip).unwrap().1.clone();
    assert_eq!((c.frames, c.pace.speed, c.pace.maintain_pitch), (240, 15_000, true));
    // 범위 밖은 거부, 같은 값이면 바꿀 것이 없다.
    assert_eq!(speed(&mut p, clip, 0, false, false), Err(EditError::BadSpeed));
    assert_eq!(
        p.apply(EditCommand::SetSpeed {
            clips: vec![clip],
            speed: 15_000,
            reverse: false,
            maintain_pitch: true,
            ripple: false,
            duration: None,
        }),
        Err(EditError::Unchanged)
    );
    // 저장했다 열어도 남는다.
    let reopened = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(reopened.sequence(), p.sequence());
}

#[test]
fn slowing_down_stops_at_the_next_clip_unless_it_ripples() {
    let mut p = loaded();
    p.apply(EditCommand::AddEdit { at: SeqFrame(120) }).unwrap();
    let first = v1(&p);
    // 앞 조각을 50%로: 리플이 아니면 다음 클립(120) 앞까지만 늘어난다(원본의 앞 60프레임만 보인다).
    speed(&mut p, first, 50, false, false).unwrap();
    assert_eq!(clips_on(&p, "V1")[0].1, 120);
    assert_eq!(clips_on(&p, "V1")[1].0, 120);
    p.undo();
    // 리플이면 240으로 늘고 뒤 클립(소리도)이 120만큼 밀린다.
    speed(&mut p, first, 50, false, true).unwrap();
    let (video, audio) = (clips_on(&p, "V1"), clips_on(&p, "A1"));
    assert_eq!((video[0].1, video[1].0, video[1].1), (240, 240, 480));
    assert_eq!((audio[0].1, audio[1].0), (240, 240));
    // 다시 빠르게(100%, 리플)면 뒤 클립을 당긴다.
    speed(&mut p, first, 100, false, true).unwrap();
    assert_eq!(clips_on(&p, "V1")[1].0, 120);
}

#[test]
fn trims_splits_and_slips_follow_the_speed_and_direction() {
    let mut p = loaded();
    let clip = v1(&p);
    speed(&mut p, clip, 200, false, false).unwrap();
    // 시작을 10프레임 다듬으면 원본은 20프레임 뒤에서 시작한다.
    p.apply(EditCommand::Trim {
        clip,
        edge: Edge::In,
        delta: 10,
        ripple: false,
        linked: false,
    })
    .unwrap();
    assert_eq!(shows(&p, clip, 10), 20);
    p.undo();
    // 역방향 클립을 나누면 왼쪽은 원본 끝쪽, 오른쪽은 처음 쪽을 보인다.
    speed(&mut p, clip, 100, true, false).unwrap();
    p.apply(EditCommand::AddEdit { at: SeqFrame(100) }).unwrap();
    let parts = clips_on(&p, "V1");
    let (left, right) = (parts[0].2, parts[1].2);
    assert_eq!((shows(&p, left, 0), shows(&p, left, 99)), (359, 260));
    assert_eq!((shows(&p, right, 100), shows(&p, right, 359)), (259, 0));
    // 역방향 클립의 끝을 당기면(10프레임 짧게) 원본의 앞 10프레임이 빠진다.
    p.apply(EditCommand::Trim {
        clip: right,
        edge: Edge::Out,
        delta: -10,
        ripple: false,
        linked: false,
    })
    .unwrap();
    assert_eq!(shows(&p, right, 349), 10);
    assert_eq!(shows(&p, right, 100), 259);
}

#[test]
fn frame_holds_freeze_the_picture_at_the_playhead() {
    let mut p = loaded();
    let clip = v1(&p);
    // 프레임 고정 추가: 100에서 나누고 뒤쪽은 원본 100프레임을 끝까지 보인다. 소리는 나누지 않는다.
    p.apply(EditCommand::AddFrameHold {
        clips: vec![clip],
        at: SeqFrame(100),
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "프레임 고정 추가");
    let video = clips_on(&p, "V1");
    assert_eq!(
        video.iter().map(|c| (c.0, c.1)).collect::<Vec<_>>(),
        [(0, 100), (100, 360)]
    );
    assert_eq!(clips_on(&p, "A1").len(), 1);
    let held = video[1].2;
    assert_eq!(p.selection(), [held]);
    assert_eq!((shows(&p, held, 100), shows(&p, held, 300)), (100, 100));
    let c = p.sequence().unwrap().clip(held).unwrap().1.clone();
    assert_eq!(c.link, None);
    assert_eq!(c.pace.hold, Some(fps30().frame_to_tick(100)));
    // 재생 헤드가 영상 클립 위에 없으면 할 수 없다.
    assert_eq!(
        p.apply(EditCommand::AddFrameHold {
            clips: vec![clips_on(&p, "A1")[0].2],
            at: SeqFrame(50),
        }),
        Err(EditError::NoVideoClipAt)
    );
    p.undo();

    // 프레임 고정 세그먼트 삽입: 100에 2초(60프레임)짜리 멈춘 화면을 끼우고 뒤(소리도)를 민다.
    p.apply(EditCommand::InsertFrameHoldSegment {
        clip,
        at: SeqFrame(100),
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "프레임 고정 세그먼트 삽입");
    let video = clips_on(&p, "V1");
    assert_eq!(
        video.iter().map(|c| (c.0, c.1)).collect::<Vec<_>>(),
        [(0, 100), (100, 160), (160, 420)]
    );
    assert_eq!(shows(&p, video[1].2, 130), 100);
    assert_eq!(shows(&p, video[2].2, 160), 100, "the rest continues after the hold");
    let audio = clips_on(&p, "A1");
    assert_eq!(
        audio.iter().map(|c| (c.0, c.1)).collect::<Vec<_>>(),
        [(0, 100), (160, 420)]
    );
}

#[test]
fn fit_and_fill_frame_scale_video_clips() {
    // 16:9 원본이 9:16 화면을 채우려면 화면에 맞춘 크기의 3.16배.
    assert_eq!(katarina_core::fill_scale((1280, 720), (720, 1280)), 3161);
    assert_eq!(katarina_core::fill_scale((1920, 1080), (1920, 1080)), 1000);
    let mut p = loaded();
    let clip = v1(&p);
    p.apply(EditCommand::SequenceSettings {
        name: String::new(),
        width: 720,
        height: 1280,
        sample_rate: 48_000,
        scale_motion: true,
        sdr: Default::default(),
    })
    .unwrap();
    let fit = |p: &mut Project, fill| {
        p.apply(EditCommand::FitFrame {
            clips: vec![clip],
            at: SeqFrame(0),
            fill,
        })
    };
    fit(&mut p, true).unwrap();
    assert_eq!(p.history().last().unwrap().label, "프레임 채우기");
    let effects = p.sequence().unwrap().clip(clip).unwrap().1.effects;
    assert_eq!((effects.scale, effects.position), (3161, None));
    assert_eq!(fit(&mut p, true), Err(EditError::Unchanged));
    fit(&mut p, false).unwrap();
    assert_eq!(p.history().last().unwrap().label, "프레임에 맞춤");
    assert_eq!(p.sequence().unwrap().clip(clip).unwrap().1.effects.scale, 1000);

    // 프레임 크기로 비율 조정을 끄면 원본 크기가 기준이고(비율은 그대로), 되돌릴 수 있고, 프레임에 맞춤·채우기는
    // 다시 켠다. 소리 클립에는 쓰지 않는다.
    let scale_to_frame = |p: &mut Project, on| p.apply(EditCommand::ScaleToFrame { clips: vec![clip], on });
    let flag = |p: &Project| p.sequence().unwrap().clip(clip).unwrap().1.effects.scale_to_frame;
    assert_eq!(scale_to_frame(&mut p, true), Err(EditError::Unchanged));
    scale_to_frame(&mut p, false).unwrap();
    assert_eq!(p.history().last().unwrap().label, "프레임 크기로 비율 조정");
    let effects = p.sequence().unwrap().clip(clip).unwrap().1.effects;
    assert_eq!((effects.scale_to_frame, effects.scale), (false, 1000));
    assert!(!effects.is_plain_picture());
    // 1920×1080 원본이 720×1280 화면에: 맞추면 원본 픽셀 하나가 0.375, 원본 크기면 1.
    assert_eq!(effects.base_fit((1920, 1080), (720, 1280), (720, 1280)), 1.0);
    assert_eq!(
        Effects::default().base_fit((1920, 1080), (720, 1280), (720, 1280)),
        0.375
    );
    p.undo().unwrap();
    assert!(flag(&p));
    scale_to_frame(&mut p, false).unwrap();
    fit(&mut p, true).unwrap();
    assert!(flag(&p));
    let a1 = p.sequence().unwrap().audio_tracks()[0].clips()[0].id;
    assert_eq!(
        p.apply(EditCommand::ScaleToFrame {
            clips: vec![a1],
            on: false
        }),
        Err(EditError::Unchanged)
    );
    // 이 값이 없는 예전 프로젝트의 효과는 켜진 것으로 읽는다.
    let old: Effects = serde_json::from_str(r#"{"scale": 1500, "opacity": 1000, "volume": 0}"#).unwrap();
    assert!(old.scale_to_frame);
    assert!(
        !serde_json::to_string(&Effects::default())
            .unwrap()
            .contains("scale_to_frame")
    );

    // 필드 옵션은 저장할 뿐 그림을 바꾸지 않는다(FilmCraft와 같다). 소리 클립에는 쓰지 않는다.
    let options = katarina_core::FieldOptions {
        reverse_dominance: true,
        processing: katarina_core::FieldProcessing::AlwaysDeinterlace,
    };
    let field = |p: &mut Project, clips: Vec<ClipId>| p.apply(EditCommand::FieldOptions { clips, options });
    field(&mut p, vec![clip]).unwrap();
    assert_eq!(p.history().last().unwrap().label, "필드 옵션");
    let effects = p.sequence().unwrap().clip(clip).unwrap().1.effects;
    assert_eq!(effects.field, options);
    assert!(
        Effects {
            field: options,
            ..Effects::default()
        }
        .is_plain_picture()
    );
    assert_eq!(field(&mut p, vec![clip]), Err(EditError::Unchanged));
    assert_eq!(field(&mut p, vec![a1]), Err(EditError::Unchanged));
    assert!(!serde_json::to_string(&Effects::default()).unwrap().contains("field"));

    // 시간 보간: 동영상 클립에만 쓴다. 켜면 속도가 100%여도 클립 시간으로 읽는다(사이 장을 그리려고).
    use katarina_core::{TimeInterpolation, Timing};
    let interpolate =
        |p: &mut Project, clips: Vec<ClipId>, mode| p.apply(EditCommand::TimeInterpolation { clips, mode });
    let timing = |p: &Project| Timing::of(p.sequence().unwrap().clip(clip).unwrap().1);
    assert_eq!(timing(&p), None);
    interpolate(&mut p, vec![clip, a1], TimeInterpolation::FrameBlending).unwrap();
    assert_eq!(p.history().last().unwrap().label, "시간 보간: 프레임 혼합");
    let read = timing(&p).unwrap();
    assert!(read.pace.is_normal());
    assert_eq!(read.interpolation, TimeInterpolation::FrameBlending);
    let a1_effects = p.sequence().unwrap().clip(a1).unwrap().1.effects;
    assert_eq!(a1_effects.interpolation, TimeInterpolation::FrameSampling);
    assert_eq!(
        interpolate(&mut p, vec![clip], TimeInterpolation::FrameBlending),
        Err(EditError::Unchanged)
    );
    let saved = Project::from_json(&p.to_json()).unwrap();
    let effects = saved.sequence().unwrap().clip(clip).unwrap().1.effects;
    assert_eq!(effects.interpolation, TimeInterpolation::FrameBlending);
    assert!(
        Effects {
            interpolation: TimeInterpolation::OpticalFlow,
            ..Effects::default()
        }
        .is_plain_picture()
    );
    assert!(
        !serde_json::to_string(&Effects::default())
            .unwrap()
            .contains("interpolation")
    );
    p.undo().unwrap();
    assert_eq!(timing(&p), None);
}

#[test]
fn keyframe_places_follow_speed_and_reverse() {
    for (percent, reverse) in [
        (100, false),
        (200, false),
        (50, false),
        (37, false),
        (100, true),
        (250, true),
    ] {
        let mut p = loaded();
        let clip = v1(&p);
        if (percent, reverse) != (100, false) {
            speed(&mut p, clip, percent, reverse, true).unwrap();
        }
        let seq = p.sequence().unwrap();
        let c = seq.clip(clip).unwrap().1;
        // 재생 헤드에 찍은 키프레임은 그 프레임에 놓인다(◀ ▶와 키프레임 줄).
        for f in c.start.0..c.end().0 {
            let at = c.key_time(SeqFrame(f), fps30());
            assert_eq!(
                c.key_frame(at, fps30()),
                SeqFrame(f),
                "{percent}% reverse {reverse} at {f}"
            );
        }
    }
}

#[test]
fn frame_hold_options_hold_the_chosen_frame_and_let_it_go_again() {
    use katarina_core::HoldOn;
    let mut p = loaded();
    let clip = v1(&p);
    let hold = |p: &mut Project, on: Option<HoldOn>| {
        p.apply(EditCommand::FrameHoldOptions {
            clips: vec![clip],
            hold: on,
        })
    };
    // 끝 표시: 마지막 프레임(359). 재생 헤드: 그 자리의 원본 프레임. 소스 타임코드: 그 원본 프레임.
    hold(&mut p, Some(HoldOn::Out)).unwrap();
    assert_eq!(p.history().last().unwrap().label, "프레임 고정 옵션");
    assert_eq!((shows(&p, clip, 0), shows(&p, clip, 200)), (359, 359));
    hold(&mut p, Some(HoldOn::Playhead(SeqFrame(42)))).unwrap();
    assert_eq!(shows(&p, clip, 300), 42);
    hold(&mut p, Some(HoldOn::Source(fps30().frame_to_tick(500)))).unwrap();
    assert_eq!(shows(&p, clip, 300), 359, "원본 안으로 맞춘다");
    hold(&mut p, Some(HoldOn::In)).unwrap();
    assert_eq!(shows(&p, clip, 300), 0);
    assert_eq!(hold(&mut p, Some(HoldOn::In)), Err(EditError::Unchanged));
    // 고정을 풀면 다시 움직인다. 소리 클립은 고를 수 없다.
    hold(&mut p, None).unwrap();
    assert_eq!(shows(&p, clip, 300), 300);
    assert_eq!(
        p.apply(EditCommand::FrameHoldOptions {
            clips: vec![clips_on(&p, "A1")[0].2],
            hold: Some(HoldOn::In),
        }),
        Err(EditError::NothingSelected)
    );
    // 50 % 속도 클립에 프레임 고정을 추가한 조각(원본 50부터 620프레임)은 원본이 모자라 풀 수 없다.
    speed(&mut p, clip, 50, false, true).unwrap();
    p.apply(EditCommand::AddFrameHold {
        clips: vec![clip],
        at: SeqFrame(100),
    })
    .unwrap();
    let held = clips_on(&p, "V1")[1].2;
    assert_eq!(
        p.apply(EditCommand::FrameHoldOptions {
            clips: vec![held],
            hold: None,
        }),
        Err(EditError::MediaTooShort)
    );
}

fn stretch(p: &mut Project, clip: ClipId, edge: Edge, delta: i64, linked: bool) -> Result<(), EditError> {
    p.apply(EditCommand::RateStretch {
        clip,
        edge,
        delta,
        linked,
    })
}

fn pace_of(p: &Project, clip: ClipId) -> u32 {
    p.sequence().unwrap().clip(clip).unwrap().1.pace.speed
}

/// 속도 조정 도구(FilmCraft·프리미어와 같다): 끝을 끌면 같은 원본 구간을 새 길이에 보이도록 속도가 바뀌고, 연결
/// 클립도 같은 속도가 된다. 이웃 클립을 덮지 않고 한 프레임보다 짧아지지 않는다.
#[test]
fn rate_stretch_fits_the_same_source_into_the_dragged_length() {
    let mut p = loaded();
    p.apply(EditCommand::AddEdit { at: SeqFrame(120) }).unwrap();
    let [first, second] = [clips_on(&p, "V1")[0].2, clips_on(&p, "V1")[1].2];
    let first_audio = clips_on(&p, "A1")[0].2;

    // 끝을 60프레임 당기면(120 → 60) 같은 원본 120프레임을 200%로 보인다. 소리도 함께.
    stretch(&mut p, first, Edge::Out, -60, true).unwrap();
    assert_eq!(clips_on(&p, "V1")[0].1, 60);
    assert_eq!((pace_of(&p, first), pace_of(&p, first_audio)), (20_000, 20_000));
    assert_eq!((shows(&p, first, 0), shows(&p, first, 59)), (0, 118));
    assert_eq!(clips_on(&p, "A1")[0].1, 60);
    assert_eq!(
        EditCommand::RateStretch {
            clip: first,
            edge: Edge::Out,
            delta: 1,
            linked: true
        }
        .label(),
        "속도 조정"
    );
    // 다음 클립(120)까지만 늘어난다: 끝을 100 끌어도 120에서 멈추고 다시 100%다.
    stretch(&mut p, first, Edge::Out, 100, true).unwrap();
    assert_eq!(clips_on(&p, "V1")[0].1, 120);
    assert_eq!(pace_of(&p, first), 10_000);
    // 더 늘릴 자리가 없으면 바뀌지 않는다.
    assert_eq!(stretch(&mut p, first, Edge::Out, 10, true), Err(EditError::Unchanged));

    // 뒤 클립의 시작을 120 끌면(240 → 120프레임) 원본 240프레임을 200%로, 클립은 240에서 시작한다. ⌥(연결 없이)면
    // 소리는 그대로다.
    stretch(&mut p, second, Edge::In, 120, false).unwrap();
    assert_eq!(clips_on(&p, "V1")[1].0, 240);
    assert_eq!(pace_of(&p, second), 20_000);
    assert_eq!((shows(&p, second, 240), shows(&p, second, 359)), (120, 358));
    assert_eq!(clips_on(&p, "A1")[1].0, 120);
    // 한 프레임보다 짧아지지 않는다.
    stretch(&mut p, second, Edge::In, 500, false).unwrap();
    assert_eq!(clips_on(&p, "V1")[1].1 - clips_on(&p, "V1")[1].0, 1);
    // 되돌리면 한 번에 하나씩 돌아간다.
    p.undo();
    p.undo();
    assert_eq!(clips_on(&p, "V1")[1].0, 120);
    assert_eq!(pace_of(&p, second), 10_000);
}
