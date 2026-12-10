//! 파일 ▸ 새로 만들기의 합성 항목: 조정 레이어, 컬러 바 및 톤, 색상 매트, 블랙 비디오, 범용 카운트다운 리더, 투명
//! 비디오.

use std::path::PathBuf;

use katarina_core::{
    AssetId, EditCommand, EditError, FrameRate, MediaInfo, MediaKind, PlaceTrack, Project, ProjectFileError, SeqFrame,
    Synthetic, TICKS_PER_SECOND, Tick, VideoStreamInfo,
};

fn seconds(n: i64) -> Tick {
    Tick(n * TICKS_PER_SECOND as i64)
}

fn fps30() -> FrameRate {
    FrameRate::new(30, 1).unwrap()
}

/// 12초(360프레임) 1280×720 영상을 V1에 놓은 프로젝트.
fn loaded() -> Project {
    let info = MediaInfo {
        path: PathBuf::from("/videos/해변.mp4"),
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
        audio: None,
        notices: Vec::new(),
        timecode: None,
        synthetic: None,
        identity: None,
        image_sequence: None,
    };
    let mut p = Project::new();
    p.apply(EditCommand::Import(info)).unwrap();
    p
}

fn new_item(p: &mut Project, kind: Synthetic, name: &str) -> AssetId {
    p.apply(EditCommand::NewSynthetic {
        kind,
        name: name.into(),
        size: None,
        duration: None,
    })
    .unwrap();
    p.synthetic_items().last().unwrap().id
}

/// 보는 시퀀스의 `track`(V1, V2…) `at`에 원본의 `[0, frames)`를 덮어쓴다.
fn place(p: &mut Project, asset: AssetId, track: &str, frames: i64, at: i64) {
    let seq = p.sequence().unwrap();
    let video = Some(PlaceTrack::Track(seq.tracks().find(|t| t.name == track).unwrap().id));
    p.apply(EditCommand::Place {
        asset,
        source_in: Tick(0),
        frames,
        at: SeqFrame(at),
        video,
        audio: None,
        insert: false,
    })
    .unwrap();
}

#[test]
fn new_items_take_the_sequence_size_and_rate_and_last_five_seconds() {
    // 시퀀스가 없으면 FilmCraft의 기본 시퀀스(1920×1080, 23.976).
    let mut empty = Project::new();
    let black = new_item(&mut empty, Synthetic::BlackVideo, "");
    let item = empty.synthetic_item(black).unwrap();
    assert_eq!(
        (item.name.as_str(), item.width, item.height),
        ("블랙 비디오", 1920, 1080)
    );
    assert_eq!(item.frame_rate, FrameRate::new(24_000, 1001).unwrap());
    // 5초는 가장 가까운 프레임 수다(119.88 → 120, 사진과 같다).
    assert_eq!(item.frames, 120);
    assert_eq!(empty.history().last().unwrap().label, "새 블랙 비디오");

    let mut p = loaded();
    let adjustment = new_item(&mut p, Synthetic::Adjustment, "  ");
    let matte = new_item(&mut p, Synthetic::ColorMatte { color: [200, 30, 10] }, "빨강");
    let item = p.synthetic_item(adjustment).unwrap();
    assert_eq!(
        (item.name.as_str(), item.width, item.height),
        ("조정 레이어", 1280, 720)
    );
    assert_eq!((item.frame_rate, item.frames), (fps30(), 150));
    // 원본처럼 쓴다: 파일이 없는 합성 항목, 길이 제한 없음, 처음 놓는 길이는 5초.
    let source = p.asset(matte).unwrap();
    assert_eq!(source.info.kind, MediaKind::Synthetic);
    assert_eq!(
        source.info.synthetic,
        Some(Synthetic::ColorMatte { color: [200, 30, 10] })
    );
    assert_eq!(source.info.placement_frames(fps30()), 150);
    assert!(source.info.duration() > seconds(3600));
    // 크기와 길이를 주면 그대로, 맞지 않으면 거부한다.
    p.apply(EditCommand::NewSynthetic {
        kind: Synthetic::TransparentVideo,
        name: String::new(),
        size: Some((640, 480)),
        duration: Some(seconds(2)),
    })
    .unwrap();
    let item = p.synthetic_items().last().unwrap();
    assert_eq!((item.width, item.height, item.frames), (640, 480, 60));
    for (size, length) in [((0, 480), 2), ((640, 20_000), 2), ((640, 480), 40_000)] {
        assert_eq!(
            p.apply(EditCommand::NewSynthetic {
                kind: Synthetic::BlackVideo,
                name: String::new(),
                size: Some(size),
                duration: Some(seconds(length)),
            }),
            Err(EditError::BadSyntheticItem)
        );
    }
}

#[test]
fn synthetic_items_are_renamed_duplicated_cleared_and_saved() {
    let mut p = loaded();
    let matte = new_item(&mut p, Synthetic::ColorMatte { color: [1, 2, 3] }, "");
    p.apply(EditCommand::RenameItem {
        item: matte,
        name: "배경".into(),
    })
    .unwrap();
    // 이름에 `.`이나 `/`가 있어도 그대로 보인다(경로에서 뽑지 않는다).
    p.apply(EditCommand::RenameItem {
        item: matte,
        name: "배경.v2/최종".into(),
    })
    .unwrap();
    assert_eq!(p.asset(matte).unwrap().name(), "배경.v2/최종");
    p.undo();
    assert_eq!(p.asset(matte).unwrap().name(), "배경");
    p.apply(EditCommand::DuplicateItems { items: vec![matte] }).unwrap();
    let copy = p.synthetic_items().last().unwrap().clone();
    assert_ne!(copy.id, matte);
    assert_eq!(copy.kind, Synthetic::ColorMatte { color: [1, 2, 3] });
    assert!(copy.name.starts_with("배경"));
    // 색을 바꾼다(같은 색이면 바뀌지 않는다, 색상 매트가 아니면 거부).
    p.apply(EditCommand::SetMatteColor {
        item: matte,
        color: [9, 9, 9],
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "색상 매트 색상");
    assert_eq!(
        p.asset(matte).unwrap().info.synthetic,
        Some(Synthetic::ColorMatte { color: [9, 9, 9] })
    );
    assert_eq!(
        p.apply(EditCommand::SetMatteColor {
            item: matte,
            color: [9, 9, 9],
        }),
        Err(EditError::Unchanged)
    );
    let black = new_item(&mut p, Synthetic::BlackVideo, "");
    assert!(
        p.apply(EditCommand::SetMatteColor {
            item: black,
            color: [9, 9, 9],
        })
        .is_err()
    );

    // 시퀀스에 놓은 채로 저장했다 연다.
    place(&mut p, matte, "V1", 30, 400);
    let opened = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(opened.synthetic_items(), p.synthetic_items());
    assert_eq!(opened.render_plan().unwrap(), p.render_plan().unwrap());
    // 새로 만드는 번호는 합성 항목 번호와 겹치지 않는다.
    let mut opened = opened;
    let next = new_item(&mut opened, Synthetic::Adjustment, "");
    assert!(p.synthetic_items().iter().all(|s| s.id != next));

    // 지우면 그 클립도 빠지고, 되돌리면 돌아온다.
    p.apply(EditCommand::ClearItems { items: vec![matte] }).unwrap();
    assert!(p.synthetic_item(matte).is_none());
    assert!(p.sequence().unwrap().clips().all(|c| c.asset != matte));
    p.undo();
    assert!(p.sequence().unwrap().clips().any(|c| c.asset == matte));

    // 망가진 크기는 망가진 파일이다.
    let mut json: serde_json::Value = serde_json::from_str(&p.to_json()).unwrap();
    json["document"]["synthetic"][0]["width"] = serde_json::json!(0);
    assert!(matches!(
        Project::from_json(&json.to_string()),
        Err(ProjectFileError::Damaged(_))
    ));
}

#[test]
fn an_adjustment_layer_is_drawn_over_the_tracks_below_it() {
    let mut p = loaded();
    let film = p.assets()[0].id;
    let adjustment = new_item(&mut p, Synthetic::Adjustment, "");
    place(&mut p, adjustment, "V2", 60, 30);
    let plan = p.render_plan().unwrap();
    // 0–30은 영상 하나, 30–90은 영상 위에 조정 레이어를 얹은 층, 그 뒤는 다시 영상 하나.
    let at = |f: i64| plan.frame_at(SeqFrame(f)).unwrap();
    assert_eq!((at(0).asset, at(0).stack), (Some(film), None));
    let stack = &plan.stacks[at(40).stack.unwrap()];
    assert_eq!(
        stack.layers.iter().map(|l| l.asset).collect::<Vec<_>>(),
        vec![film, adjustment]
    );
    assert!(stack.covered);
    assert_eq!(at(100).stack, None);
    // 아래에 아무것도 없으면 조정 레이어 혼자다(그림이 없으니 검정).
    place(&mut p, adjustment, "V2", 30, 400);
    let plan = p.render_plan().unwrap();
    assert_eq!(plan.frame_at(SeqFrame(410)).unwrap().asset, Some(adjustment));
}

#[test]
fn bars_and_tone_and_the_counting_leader_carry_stereo_sound_and_are_saved() {
    let mut p = loaded();
    let bars = new_item(&mut p, Synthetic::BarsAndTone, "");
    let leader = new_item(&mut p, Synthetic::CountingLeader, "");
    let black = new_item(&mut p, Synthetic::BlackVideo, "");
    assert_eq!(p.history().last().unwrap().label, "새 블랙 비디오");
    for (id, name) in [(bars, "컬러 바 및 톤"), (leader, "범용 카운트다운 리더")] {
        let source = p.asset(id).unwrap();
        assert_eq!(source.name(), name);
        let audio = source.info.audio.as_ref().expect("sound");
        assert_eq!((audio.sample_rate, audio.channels), (48_000, 2));
        assert_eq!(source.info.synthetic.unwrap().color(), None);
    }
    assert!(p.asset(black).unwrap().info.audio.is_none());
    // 놓으면 영상과 소리가 함께 놓이고, 저장했다 열어도 같다.
    let seq = p.sequence().unwrap();
    let (video, audio) = (
        seq.tracks().find(|t| t.name == "V2").unwrap().id,
        seq.audio_tracks()[0].id,
    );
    p.apply(EditCommand::Place {
        asset: leader,
        source_in: Tick(0),
        frames: 60,
        at: SeqFrame(0),
        video: Some(PlaceTrack::Track(video)),
        audio: Some(PlaceTrack::Track(audio)),
        insert: false,
    })
    .unwrap();
    assert_eq!(p.sequence().unwrap().clips().filter(|c| c.asset == leader).count(), 2);
    let json = p.to_json();
    assert!(json.contains("\"bars_and_tone\"") && json.contains("\"counting_leader\""));
    let opened = Project::from_json(&json).unwrap();
    assert_eq!(opened.synthetic_items(), p.synthetic_items());
    assert_eq!(opened.render_plan().unwrap(), p.render_plan().unwrap());
}
