//! 시퀀스 여러 개(새 시퀀스, 탭, 시퀀스마다의 재생 헤드), 시퀀스를 다른 시퀀스에 클립으로 놓기, 중첩 명령.

use std::path::PathBuf;

use katarina_core::{
    AssetId, AudioStreamInfo, ClipId, EditCommand, EditError, FrameRate, LinkId, MediaInfo, MediaKind, PlaceTrack,
    Project, SeqFrame, Sequence, Tick, TrackChange, TrackId, TransitionKind, VideoStreamInfo,
};

fn fps30() -> FrameRate {
    FrameRate::new(30, 1).unwrap()
}

/// 12초(360프레임) 1280×720 영상 "해변" 하나를 V1·A1에 놓은 프로젝트.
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
    p.apply(EditCommand::Import(info)).unwrap();
    p
}

fn track_in(seq: &Sequence, name: &str) -> TrackId {
    seq.tracks().find(|t| t.name == name).unwrap().id
}

/// 트랙의 클립 배치: (시작, 끝, 원본 번호).
fn lane_in(seq: &Sequence, name: &str) -> Vec<(i64, i64, u64)> {
    let t = seq.tracks().find(|t| t.name == name).unwrap();
    t.clips().iter().map(|c| (c.start.0, c.end().0, c.asset.0)).collect()
}

fn lane(p: &Project, name: &str) -> Vec<(i64, i64, u64)> {
    lane_in(p.sequence().unwrap(), name)
}

fn ids_in(seq: &Sequence, name: &str) -> Vec<ClipId> {
    let t = seq.tracks().find(|t| t.name == name).unwrap();
    t.clips().iter().map(|c| c.id).collect()
}

fn ids_on(p: &Project, name: &str) -> Vec<ClipId> {
    ids_in(p.sequence().unwrap(), name)
}

fn link(p: &Project, clip: ClipId) -> Option<LinkId> {
    p.sequence().unwrap().clip(clip).unwrap().1.link
}

fn new_sequence(p: &mut Project, name: &str) -> AssetId {
    p.apply(EditCommand::NewSequence {
        name: name.into(),
        width: 1280,
        height: 720,
        frame_rate: fps30(),
        sample_rate: 48_000,
    })
    .unwrap();
    p.active_sequence().unwrap()
}

/// 원본(파일이나 시퀀스)의 `[0, frames)`를 `video`·`audio` 트랙의 `at`에 놓는다.
fn place_on(
    p: &mut Project,
    asset: AssetId,
    frames: i64,
    at: i64,
    video: Option<&str>,
    audio: Option<&str>,
) -> Result<(), EditError> {
    let seq = p.sequence().unwrap();
    let on = |name: Option<&str>| name.map(|n| PlaceTrack::Track(track_in(seq, n)));
    let (video, audio) = (on(video), on(audio));
    p.apply(EditCommand::Place {
        asset,
        source_in: Tick(0),
        frames,
        at: SeqFrame(at),
        video,
        audio,
        insert: false,
    })
}

fn place(p: &mut Project, asset: AssetId, frames: i64, at: i64) -> Result<(), EditError> {
    place_on(p, asset, frames, at, Some("V1"), Some("A1"))
}

fn nest(p: &mut Project, clips: &[ClipId], name: &str) -> Result<(), EditError> {
    p.apply(EditCommand::Nest {
        clips: clips.to_vec(),
        name: name.into(),
    })
}

#[test]
fn new_sequences_open_in_tabs_and_keep_their_own_playhead() {
    let mut p = loaded();
    let first = p.active_sequence().unwrap();
    assert_eq!(p.open_sequences(), [first]);
    p.set_playhead(SeqFrame(77));
    p.select(Some(ids_on(&p, "V1")[0]));

    // 새 시퀀스: 빈 시퀀스가 탭 끝에 열려 앞에 나온다. 이름을 비우면 다음 번호다.
    let second = new_sequence(&mut p, "");
    assert_eq!(p.history().last().unwrap().label, "새 시퀀스");
    assert_eq!(p.open_sequences(), [first, second]);
    let seq = p.sequence().unwrap();
    assert_eq!((seq.id(), seq.name.as_str(), seq.duration()), (second, "시퀀스 02", 0));
    assert_eq!((seq.video_tracks().len(), seq.audio_tracks().len()), (3, 3));
    assert_eq!(p.playhead(), SeqFrame(0));
    assert!(p.selection().is_empty());
    assert_eq!(p.sequences().count(), 2);

    // 첫 시퀀스의 탭으로 돌아가면 보던 자리로 간다. 편집은 보는 시퀀스에만 일어난다.
    assert!(p.open_sequence(first));
    assert_eq!((p.active_sequence(), p.playhead()), (Some(first), SeqFrame(77)));
    assert_eq!(p.open_sequences(), [first, second], "the tab keeps its place");
    p.apply(EditCommand::AddEdit { at: SeqFrame(100) }).unwrap();
    assert_eq!(lane(&p, "V1").len(), 2);
    assert_eq!(p.sequence_by_id(second).unwrap().duration(), 0);

    // 보던 탭을 닫으면 남은 맨 오른쪽 탭으로 간다. 시퀀스는 프로젝트에 남는다.
    p.close_sequence(first);
    assert_eq!((p.active_sequence(), p.open_sequences()), (Some(second), &[second][..]));
    p.close_sequence(second);
    assert!(p.sequence().is_none());
    assert_eq!(
        p.apply(EditCommand::AddEdit { at: SeqFrame(10) }),
        Err(EditError::NoSequence)
    );
    assert_eq!(p.sequences().count(), 2);
    assert!(!p.open_sequence(AssetId(9999)));
    assert!(p.open_sequence(first));
    assert_eq!(p.playhead(), SeqFrame(77));

    // 설정은 시퀀스 설정과 같은 범위다.
    let bad = |width, sample_rate| EditCommand::NewSequence {
        name: String::new(),
        width,
        height: 720,
        frame_rate: fps30(),
        sample_rate,
    };
    assert_eq!(p.apply(bad(1281, 48_000)), Err(EditError::BadFrameSize));
    assert_eq!(p.apply(bad(1280, 1_000)), Err(EditError::BadSampleRate));

    // 새 시퀀스를 되돌리면 탭도 사라지고, 다시 실행하면 다시 열린다.
    p.open_sequence(second);
    p.open_sequence(first);
    p.undo();
    assert_eq!(p.undo(), Some("새 시퀀스"));
    assert_eq!(p.sequences().count(), 1);
    assert_eq!((p.active_sequence(), p.open_sequences()), (Some(first), &[first][..]));
    p.redo();
    assert_eq!(p.open_sequences(), [first, second]);

    // 저장했다 열면 시퀀스들과 열린 탭, 보던 시퀀스가 그대로다.
    let q = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(q.sequences().collect::<Vec<_>>(), p.sequences().collect::<Vec<_>>());
    assert_eq!(
        (q.open_sequences(), q.active_sequence()),
        (p.open_sequences(), p.active_sequence())
    );
}

#[test]
fn a_project_file_with_one_sequence_from_the_first_format_still_opens() {
    let p = loaded();
    let mut file: serde_json::Value = serde_json::from_str(&p.to_json()).unwrap();
    let doc = file["document"].as_object_mut().unwrap();
    let mut old = doc.remove("sequences").unwrap()[0].take();
    old.as_object_mut().unwrap().remove("id");
    doc.insert("sequence".into(), old);
    let top = file.as_object_mut().unwrap();
    top.insert("version".into(), 1.into());
    top.remove("open");
    top.remove("active");

    let q = Project::from_json(&file.to_string()).unwrap();
    assert_eq!(q.sequences().count(), 1);
    assert_eq!(lane(&q, "V1"), lane(&p, "V1"));
    // 시퀀스는 다른 것과 겹치지 않는 번호를 받고 타임라인에 열린다.
    let id = q.active_sequence().unwrap();
    assert_eq!(q.open_sequences(), [id]);
    assert!(q.assets().iter().all(|a| a.id != id));
    assert!(q.sequence().unwrap().clips().all(|c| c.id.0 != id.0));
}

#[test]
fn a_sequence_is_placed_in_another_like_a_clip_but_never_inside_itself() {
    let mut p = loaded();
    let first = p.active_sequence().unwrap();
    let second = new_sequence(&mut p, "묶음");

    // 시퀀스는 원본처럼 보인다: 그 크기·길이의 영상과 소리.
    let source = p.asset(first).unwrap().clone();
    assert_eq!(
        (source.info.kind, source.name().as_str(), source.info.frame_count),
        (MediaKind::Sequence, "시퀀스 01", 360)
    );
    assert!(p.assets().iter().all(|a| a.id != first), "not a file of the project");
    place(&mut p, first, 360, 0).unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 360, first.0)]);
    assert_eq!(lane(&p, "A1"), [(0, 360, first.0)]);
    let (v, a) = (ids_on(&p, "V1")[0], ids_on(&p, "A1")[0]);
    assert!(link(&p, v).is_some() && link(&p, v) == link(&p, a));
    // 시퀀스 길이를 넘는 구간은 놓을 수 없다.
    assert_eq!(place(&mut p, first, 400, 400), Err(EditError::SourceRange(first)));

    // 자기 자신 안에는 (다른 시퀀스를 거쳐서라도) 넣을 수 없다. 붙여넣기도 마찬가지다.
    assert_eq!(place(&mut p, second, 10, 500), Err(EditError::NestsItself));
    let clipboard = p.sequence().unwrap().copy(&[v, a]);
    p.open_sequence(first);
    assert_eq!(place(&mut p, second, 10, 500), Err(EditError::NestsItself));
    let paste = EditCommand::Paste {
        clipboard,
        at: SeqFrame(400),
        insert: false,
    };
    assert_eq!(p.apply(paste), Err(EditError::NestsItself));
    assert_eq!(lane(&p, "V1").len(), 1, "nothing changed");

    // 렌더 계획은 안에 놓인 시퀀스의 계획을 함께 갖고, 읽을 파일은 그 안의 것까지 센다.
    p.open_sequence(second);
    let plan = p.render_plan().unwrap();
    assert_eq!(plan.segments.len(), 1);
    assert_eq!(plan.segments[0].asset, Some(first));
    assert_eq!(plan.audio.len(), 1);
    assert_eq!(plan.asset(first).unwrap().info.kind, MediaKind::Sequence);
    assert_eq!(plan.nest(first).unwrap().total_frames, 360);
    let files: Vec<AssetId> = plan.media().iter().map(|a| a.id).collect();
    assert_eq!(files, [p.assets()[0].id]);

    // 시퀀스를 품은 시퀀스를 또 놓을 수 있다.
    let third = new_sequence(&mut p, "");
    assert_eq!(p.sequence().unwrap().name, "시퀀스 03");
    place(&mut p, second, 100, 0).unwrap();
    let plan = p.render_plan().unwrap();
    assert!(plan.nest(second).unwrap().nest(first).is_some());
    let reopened = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(reopened.active_sequence(), Some(third));
    assert_eq!(reopened.render_plan(), p.render_plan());

    // 안의 시퀀스를 비우면 그 자리는 검은 화면이다.
    p.open_sequence(first);
    let all = ids_on(&p, "V1");
    p.apply(EditCommand::Clear { clips: all }).unwrap();
    p.open_sequence(second);
    let plan = p.render_plan().unwrap();
    let inner = plan.nest(first).unwrap();
    assert!(inner.total_frames == 1 && inner.segments[0].is_gap() && inner.audio.is_empty());
}

#[test]
fn nest_moves_the_selected_clips_into_a_new_sequence() {
    let mut p = loaded();
    p.apply(EditCommand::AddEdit { at: SeqFrame(120) }).unwrap();
    p.apply(EditCommand::AddEdit { at: SeqFrame(240) }).unwrap();
    let first = p.active_sequence().unwrap();
    let file = p.assets()[0].id.0;
    let middle = ids_on(&p, "V1")[1];
    p.select(Some(middle));

    // 가운데 클립(과 연결된 소리)을 중첩: 그 자리에 새 시퀀스가 영상·소리 클립으로 놓인다.
    nest(&mut p, &[middle], "").unwrap();
    assert_eq!(p.history().last().unwrap().label, "중첩");
    let inner = p.sequences().last().unwrap().clone();
    assert_eq!(inner.name, "중첩 시퀀스 01");
    assert_eq!((p.active_sequence(), p.open_sequences()), (Some(first), &[first][..]));
    assert!(p.selection().is_empty());
    let n = inner.id().0;
    assert_eq!(lane(&p, "V1"), [(0, 120, file), (120, 240, n), (240, 360, file)]);
    assert_eq!(lane(&p, "A1"), [(0, 120, file), (120, 240, n), (240, 360, file)]);
    let (v, a) = (ids_on(&p, "V1")[1], ids_on(&p, "A1")[1]);
    assert!(link(&p, v).is_some() && link(&p, v) == link(&p, a));
    assert_eq!(p.sequence().unwrap().clip(v).unwrap().1.source_in, Tick(0));
    // 새 시퀀스: 설정이 같고, 옮긴 클립이 0에서 시작하며 원본 구간과 번호는 그대로다.
    let parent = p.sequence().unwrap();
    assert_eq!(
        (inner.output(), inner.sample_rate()),
        (parent.output(), parent.sample_rate())
    );
    assert_eq!((inner.video_tracks().len(), inner.audio_tracks().len()), (1, 1));
    assert_eq!(lane_in(&inner, "V1"), [(0, 120, file)]);
    assert_eq!(lane_in(&inner, "A1"), [(0, 120, file)]);
    let moved = inner.clip(middle).unwrap().1;
    assert_eq!(moved.source_in, fps30().frame_to_tick(120));

    // 되돌리면 새 시퀀스도 사라진다. 이름을 주면 그 이름이고, 비우면 쓰지 않은 다음 번호다.
    p.undo();
    assert_eq!(p.sequences().count(), 1);
    assert_eq!(lane(&p, "V1"), [(0, 120, file), (120, 240, file), (240, 360, file)]);
    p.redo();
    let last = ids_on(&p, "V1")[2];
    nest(&mut p, &[last], "끝").unwrap();
    let first_clip = ids_on(&p, "V1")[0];
    nest(&mut p, &[first_clip], "  ").unwrap();
    let names: Vec<&str> = p.sequences().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["시퀀스 01", "중첩 시퀀스 01", "끝", "중첩 시퀀스 02"]);
}

#[test]
fn nested_tracks_keep_their_places_and_transitions_between_nested_clips_go_along() {
    let mut p = loaded();
    p.apply(EditCommand::AddEdit { at: SeqFrame(120) }).unwrap();
    p.apply(EditCommand::AddEdit { at: SeqFrame(240) }).unwrap();
    let file = p.assets()[0].id;
    for at in [121, 241] {
        p.apply(EditCommand::ApplyTransition {
            kind: TransitionKind::CrossDissolve,
            at: SeqFrame(at),
            clips: Vec::new(),
        })
        .unwrap();
    }
    // V3에도 클립 하나(100–160).
    place_on(&mut p, file, 60, 100, Some("V3"), None).unwrap();
    let v1 = ids_on(&p, "V1");
    let chosen = [v1[0], v1[1], ids_on(&p, "V3")[0]];
    nest(&mut p, &chosen, "오프닝").unwrap();

    let inner = p.sequences().last().unwrap().clone();
    let n = inner.id().0;
    // 비디오 트랙은 자리를 지킨다(V1–V3). 두 클립 사이의 전환은 함께 간다.
    assert_eq!((inner.video_tracks().len(), inner.audio_tracks().len()), (3, 1));
    assert_eq!(lane_in(&inner, "V1"), [(0, 120, file.0), (120, 240, file.0)]);
    assert!(lane_in(&inner, "V2").is_empty());
    assert_eq!(lane_in(&inner, "V3"), [(100, 160, file.0)]);
    assert_eq!(lane_in(&inner, "A1"), [(0, 120, file.0), (120, 240, file.0)]);
    let dissolves = inner.video_tracks()[0].transitions();
    assert_eq!(dissolves.len(), 1);
    assert_eq!((dissolves[0].from, dissolves[0].to), (Some(v1[0]), Some(v1[1])));
    // 바깥: 가장 아래 트랙(V1)에 놓이고, 고르지 않은 클립과의 전환은 사라진다.
    assert_eq!(lane(&p, "V1"), [(0, 240, n), (240, 360, file.0)]);
    assert!(lane(&p, "V3").is_empty());
    assert_eq!(lane(&p, "A1"), [(0, 240, n), (240, 360, file.0)]);
    assert!(p.sequence().unwrap().video_tracks()[0].transitions().is_empty());
}

#[test]
fn sound_that_cannot_become_one_clip_stays_behind_and_a_copy_goes_into_the_nest() {
    // 고른 소리가 두 트랙에 있으면 영상만 중첩 클립이 된다.
    let mut p = loaded();
    let file = p.assets()[0].id;
    place_on(&mut p, file, 100, 0, None, Some("A2")).unwrap();
    let (v, a1, a2) = (ids_on(&p, "V1")[0], ids_on(&p, "A1")[0], ids_on(&p, "A2")[0]);
    nest(&mut p, &[v, a2], "").unwrap();
    let inner = p.sequences().last().unwrap().clone();
    let n = inner.id().0;
    assert_eq!(lane(&p, "V1"), [(0, 360, n)]);
    assert_eq!(lane(&p, "A1"), [(0, 360, file.0)]);
    assert_eq!(lane(&p, "A2"), [(0, 100, file.0)]);
    assert_eq!((ids_on(&p, "A1"), ids_on(&p, "A2")), (vec![a1], vec![a2]));
    assert_eq!(link(&p, a1), None, "the sound lost its picture");
    assert_eq!(link(&p, ids_on(&p, "V1")[0]), None);
    // 새 시퀀스에는 소리의 사본이 새 번호로 들어간다.
    assert_eq!(lane_in(&inner, "A1"), [(0, 360, file.0)]);
    assert_eq!(lane_in(&inner, "A2"), [(0, 100, file.0)]);
    assert!(ids_in(&inner, "A1") != [a1] && ids_in(&inner, "A2") != [a2]);
    assert_eq!(ids_in(&inner, "V1"), [v]);

    // 떨어진 두 클립을 중첩하면 사이에 남은 클립 위 트랙에 놓이고, 소리는 길이 사이에 다른 클립이 있어 남는다.
    let mut p = loaded();
    p.apply(EditCommand::AddEdit { at: SeqFrame(120) }).unwrap();
    p.apply(EditCommand::AddEdit { at: SeqFrame(240) }).unwrap();
    let v1 = ids_on(&p, "V1");
    nest(&mut p, &[v1[0], v1[2]], "").unwrap();
    let n = p.sequences().last().unwrap().id().0;
    assert_eq!(lane(&p, "V1"), [(120, 240, file.0)]);
    assert_eq!(lane(&p, "V2"), [(0, 360, n)]);
    assert_eq!(lane(&p, "A1").len(), 3);
    let a1 = ids_on(&p, "A1");
    assert_eq!((link(&p, a1[0]), link(&p, a1[2])), (None, None));
    assert!(link(&p, a1[1]).is_some());

    // 잠긴 트랙의 클립은 옮기지 않는다. 옮길 것이 없으면 거부한다.
    let mut p = loaded();
    let (v, a) = (ids_on(&p, "V1")[0], ids_on(&p, "A1")[0]);
    let seq = p.sequence().unwrap();
    let (video, audio) = (track_in(seq, "V1"), track_in(seq, "A1"));
    let lock = |p: &mut Project, track| {
        p.apply(EditCommand::Track {
            track,
            change: TrackChange::Lock(true),
        })
        .unwrap()
    };
    lock(&mut p, audio);
    nest(&mut p, &[v], "").unwrap();
    let n = p.sequences().last().unwrap().id().0;
    assert_eq!(lane(&p, "V1"), [(0, 360, n)]);
    assert_eq!(ids_on(&p, "A1"), [a]);
    lock(&mut p, video);
    let nested = ids_on(&p, "V1")[0];
    assert_eq!(nest(&mut p, &[nested], ""), Err(EditError::NothingSelected));
}
