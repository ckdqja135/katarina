//! 멀티 카메라: 소스 시퀀스 만들기(동기화 지점, 카메라마다의 트랙), 멀티 카메라 클립이 보이고 들려주는 것, 카메라
//! 바꾸기·자르기·녹화, 사용 끄기, 저장.

use std::path::PathBuf;

use katarina_core::{
    AssetId, AudioStreamInfo, ClipId, EditCommand, EditError, FrameRate, Marks, MediaInfo, MediaKind, MulticamAudio,
    PlaceTrack, Project, ProjectFileError, SeqFrame, SyncPoint, Tick, VideoStreamInfo,
};

fn fps30() -> FrameRate {
    FrameRate::new(30, 1).unwrap()
}

/// 30fps 12초(360프레임) 원본. 영상·소리가 있거나 소리만 있다.
fn media(name: &str, video: bool) -> MediaInfo {
    MediaInfo {
        path: PathBuf::from(format!("/videos/{name}")),
        kind: if video { MediaKind::Movie } else { MediaKind::AudioOnly },
        frame_rate: fps30(),
        frame_count: 360,
        video: video.then(|| VideoStreamInfo {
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
    }
}

/// 카메라 원본 둘(가, 나)과 마이크 소리 하나를 가져온 프로젝트와 그 번호들.
fn imported() -> (Project, [AssetId; 3]) {
    let mut p = Project::new();
    for (name, video) in [("가.mp4", true), ("나.mp4", true), ("마이크.wav", false)] {
        p.apply(EditCommand::Import(media(name, video))).unwrap();
    }
    let ids: Vec<AssetId> = p.assets().iter().map(|a| a.id).collect();
    (p, [ids[0], ids[1], ids[2]])
}

fn mark_in(p: &mut Project, asset: AssetId, frame: i64) {
    p.apply(EditCommand::SourceMarks {
        asset,
        marks: Marks {
            mark_in: Some(fps30().frame_to_tick(frame)),
            mark_out: None,
        },
    })
    .unwrap();
}

fn create(p: &mut Project, items: &[AssetId], audio: MulticamAudio) -> AssetId {
    p.apply(EditCommand::CreateMulticam {
        items: items.to_vec(),
        name: String::new(),
        sync: SyncPoint::InPoints,
        audio,
    })
    .unwrap();
    p.sequences().last().unwrap().id()
}

/// 시퀀스 `id`의 트랙 `name`의 클립들: (시작, 끝, 원본 번호).
fn lane(p: &Project, id: AssetId, name: &str) -> Vec<(i64, i64, AssetId)> {
    let seq = p.sequence_by_id(id).unwrap();
    let track = seq.tracks().find(|t| t.name == name).unwrap();
    track.clips().iter().map(|c| (c.start.0, c.end().0, c.asset)).collect()
}

/// 새 시퀀스를 열고 멀티 카메라 소스 시퀀스 `source` 전체를 V1·A1의 0에 놓는다. (V1 클립, A1 클립).
fn edited(p: &mut Project, source: AssetId) -> (ClipId, ClipId) {
    let frames = p.sequence_by_id(source).unwrap().duration();
    p.apply(EditCommand::NewSequence {
        name: "편집".into(),
        width: 1280,
        height: 720,
        frame_rate: fps30(),
        sample_rate: 48_000,
    })
    .unwrap();
    let seq = p.sequence().unwrap();
    let on = |name: &str| Some(PlaceTrack::Track(seq.tracks().find(|t| t.name == name).unwrap().id));
    let (video, audio) = (on("V1"), on("A1"));
    p.apply(EditCommand::Place {
        asset: source,
        source_in: Tick(0),
        frames,
        at: SeqFrame(0),
        video,
        audio,
        insert: false,
    })
    .unwrap();
    let seq = p.sequence().unwrap();
    (seq.video_tracks()[0].clips()[0].id, seq.audio_tracks()[0].clips()[0].id)
}

/// 보는 시퀀스의 렌더 계획에서 `frame`의 영상이 읽는 중첩 계획이 쓰는 원본들: (영상, 소리).
fn shown(p: &Project, frame: i64) -> (Vec<AssetId>, Vec<AssetId>) {
    let plan = p.render_plan().unwrap();
    let segment = plan
        .segments
        .iter()
        .find(|s| s.seq_start.0 <= frame && frame < s.seq_start.0 + (s.src_out.0 - s.src_in.0))
        .unwrap();
    let inner = plan.nest(segment.asset.unwrap()).expect("a nested plan");
    let mut video: Vec<AssetId> = inner.segments.iter().filter_map(|s| s.asset).collect();
    let mut audio: Vec<AssetId> = inner
        .audio
        .iter()
        .flat_map(|l| &l.segments)
        .filter_map(|s| s.asset)
        .collect();
    for list in [&mut video, &mut audio] {
        list.sort();
        list.dedup();
    }
    (video, audio)
}

fn sorted(mut ids: Vec<AssetId>) -> Vec<AssetId> {
    ids.sort();
    ids
}

fn angle(p: &Project, clip: ClipId) -> u16 {
    p.sequence().unwrap().clip(clip).unwrap().1.camera().angle
}

#[test]
fn cameras_line_up_by_their_in_points_and_each_gets_its_own_tracks() {
    let (mut p, [ga, na, mic]) = imported();
    // 가의 시작 표시 30, 나는 90: 같은 순간이 시퀀스 90에 온다. 마이크는 처음이 그 순간이다.
    mark_in(&mut p, ga, 30);
    mark_in(&mut p, na, 90);
    // 고른 순서와 달리 영상이 있는 원본이 먼저 카메라가 된다.
    let id = create(&mut p, &[ga, mic, na], MulticamAudio::Camera1);
    let seq = p.sequence_by_id(id).unwrap();
    assert_eq!(seq.name, "가.mp4 멀티캠");
    assert_eq!(seq.video_tracks().len(), 2);
    assert_eq!(seq.audio_tracks().len(), 3);
    assert_eq!(lane(&p, id, "V1"), [(60, 420, ga)]);
    assert_eq!(lane(&p, id, "V2"), [(0, 360, na)]);
    assert_eq!(lane(&p, id, "A1"), [(60, 420, ga)]);
    assert_eq!(lane(&p, id, "A2"), [(0, 360, na)]);
    assert_eq!(lane(&p, id, "A3"), [(90, 450, mic)]);
    let source = seq.multicam().unwrap();
    let names: Vec<&str> = source.cameras.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["가.mp4", "나.mp4"]);
    assert_eq!(source.cameras[0].audio, [seq.audio_tracks()[0].id]);
    assert_eq!(source.cameras[1].audio, [seq.audio_tracks()[1].id]);

    // 끝 표시가 없으면 끝: 길이가 같으면 모두 0에서 시작한다.
    p.apply(EditCommand::CreateMulticam {
        items: vec![ga, na],
        name: "끝으로".into(),
        sync: SyncPoint::OutPoints,
        audio: MulticamAudio::Camera1,
    })
    .unwrap();
    let ends = p.sequences().last().unwrap().id();
    assert_eq!(lane(&p, ends, "V1"), [(0, 360, ga)]);
    assert_eq!(lane(&p, ends, "V2"), [(0, 360, na)]);

    // 영상이 없거나 시퀀스는 카메라가 될 수 없다.
    let only_sound = EditCommand::CreateMulticam {
        items: vec![mic],
        name: String::new(),
        sync: SyncPoint::InPoints,
        audio: MulticamAudio::Camera1,
    };
    assert_eq!(p.apply(only_sound), Err(EditError::NoCameraClips));
    let nested = EditCommand::CreateMulticam {
        items: vec![ga, id],
        name: String::new(),
        sync: SyncPoint::InPoints,
        audio: MulticamAudio::Camera1,
    };
    assert_eq!(p.apply(nested), Err(EditError::NoCameraClips));
}

#[test]
fn a_multicam_clip_shows_one_camera_and_plays_the_chosen_sound() {
    let (mut p, [ga, na, mic]) = imported();
    let id = create(&mut p, &[ga, na, mic], MulticamAudio::Camera1);
    let (video, _) = edited(&mut p, id);
    // 카메라 1의 영상, 카메라 1과 마이크의 소리.
    assert_eq!(shown(&p, 10), (vec![ga], sorted(vec![ga, mic])));
    // 카메라 2로 바꾸면 영상만 바뀐다(소리는 카메라 1).
    p.apply(EditCommand::SwitchCamera {
        clips: vec![video],
        angle: 1,
    })
    .unwrap();
    assert_eq!(shown(&p, 10), (vec![na], sorted(vec![ga, mic])));
    assert_eq!(
        p.apply(EditCommand::SwitchCamera {
            clips: vec![video],
            angle: 2,
        }),
        Err(EditError::NoSuchCamera)
    );
    // 사용을 끄면 보통 중첩 클립: 모든 트랙(위 트랙의 나가 가를 가린다)과 모든 소리.
    p.apply(EditCommand::ToggleMulticam { clips: vec![video] }).unwrap();
    assert_eq!(shown(&p, 10), (vec![na], sorted(vec![ga, mic, na])));
    p.apply(EditCommand::ToggleMulticam { clips: vec![video] }).unwrap();
    assert_eq!(angle(&p, video), 1);

    // 오디오 전환: 소리도 고른 카메라(와 마이크)를 따른다. 모든 카메라: 다 들린다.
    for (audio, heard) in [
        (MulticamAudio::SwitchAudio, vec![na, mic]),
        (MulticamAudio::AllCameras, vec![ga, mic, na]),
    ] {
        let id = create(&mut p, &[ga, na, mic], audio);
        let (video, _) = edited(&mut p, id);
        p.apply(EditCommand::SwitchCamera {
            clips: vec![video],
            angle: 1,
        })
        .unwrap();
        assert_eq!(shown(&p, 10), (vec![na], sorted(heard)));
    }
}

#[test]
fn cutting_and_recording_split_only_where_the_camera_changes() {
    let (mut p, [ga, na, mic]) = imported();
    let id = create(&mut p, &[ga, na, mic], MulticamAudio::SwitchAudio);
    let (video, sound) = edited(&mut p, id);
    let pieces = |p: &Project, name: &str| -> Vec<(i64, i64, u16)> {
        let seq = p.sequence().unwrap();
        let track = seq.tracks().find(|t| t.name == name).unwrap();
        track
            .clips()
            .iter()
            .map(|c| (c.start.0, c.end().0, c.camera().angle))
            .collect()
    };
    // ⌘2: 100에서 자르고 뒤를 카메라 2로(연결된 소리도).
    p.apply(EditCommand::CutToCamera {
        at: SeqFrame(100),
        angle: 1,
    })
    .unwrap();
    assert_eq!(pieces(&p, "V1"), [(0, 100, 0), (100, 360, 1)]);
    assert_eq!(pieces(&p, "A1"), [(0, 100, 0), (100, 360, 1)]);
    assert_eq!(shown(&p, 200), (vec![na], sorted(vec![na, mic])));
    // 이미 그 카메라면 바뀌지 않는다.
    assert_eq!(
        p.apply(EditCommand::CutToCamera {
            at: SeqFrame(200),
            angle: 1,
        }),
        Err(EditError::Unchanged)
    );
    p.undo();
    assert_eq!(pieces(&p, "V1"), [(0, 360, 0)]);
    assert_eq!(angle(&p, sound), 0);
    let _ = video;

    // 녹화: 50에 1(그대로라 자르지 않는다), 150에 2, 250에 2(그대로), 300에 1, 340에서 멈춤.
    p.apply(EditCommand::RecordCameras {
        source: id,
        cuts: vec![
            (SeqFrame(50), 0),
            (SeqFrame(150), 1),
            (SeqFrame(250), 1),
            (SeqFrame(300), 0),
        ],
        end: SeqFrame(340),
    })
    .unwrap();
    assert_eq!(pieces(&p, "V1"), [(0, 150, 0), (150, 300, 1), (300, 360, 0)]);
    assert_eq!(pieces(&p, "A1"), [(0, 150, 0), (150, 300, 1), (300, 360, 0)]);
    assert_eq!(p.history().last().unwrap().label, "멀티 카메라 녹화");
    // 멈춘 자리 뒤는 원래 카메라로 남는다: 320에 2를 고르고 340에서 멈추면 340에서 다시 1.
    p.apply(EditCommand::RecordCameras {
        source: id,
        cuts: vec![(SeqFrame(320), 1)],
        end: SeqFrame(340),
    })
    .unwrap();
    assert_eq!(
        pieces(&p, "V1"),
        [(0, 150, 0), (150, 300, 1), (300, 320, 0), (320, 340, 1), (340, 360, 0)]
    );
    // 바꿀 것이 없으면 아무것도 하지 않는다.
    let unchanged = EditCommand::RecordCameras {
        source: id,
        cuts: vec![(SeqFrame(10), 0)],
        end: SeqFrame(100),
    };
    assert_eq!(p.apply(unchanged), Err(EditError::Unchanged));
}

#[test]
fn multicam_settings_are_saved_and_damaged_ones_are_caught() {
    let (mut p, [ga, na, _]) = imported();
    let id = create(&mut p, &[ga, na], MulticamAudio::SwitchAudio);
    let (video, _) = edited(&mut p, id);
    p.apply(EditCommand::SwitchCamera {
        clips: vec![video],
        angle: 1,
    })
    .unwrap();
    let saved = p.to_json();
    let back = Project::from_json(&saved).unwrap();
    assert_eq!(
        back.sequence_by_id(id).unwrap().multicam(),
        p.sequence_by_id(id).unwrap().multicam()
    );
    assert_eq!(back.sequence().unwrap().clip(video).unwrap().1.camera().angle, 1);
    let damaged = saved.replace("\"angle\": 1", "\"angle\": 99");
    assert_ne!(damaged, saved);
    assert!(matches!(
        Project::from_json(&damaged),
        Err(ProjectFileError::Damaged(_))
    ));
}

#[test]
fn the_camera_grid_shows_each_camera_in_its_own_tile_at_the_sequence_time() {
    let (mut p, [ga, na, mic]) = imported();
    let id = create(&mut p, &[ga, na, mic], MulticamAudio::Camera1);
    edited(&mut p, id);
    assert!(p.camera_grid(SeqFrame(10)).is_some());
    let (plan, columns) = p.camera_grid(SeqFrame(10)).unwrap();
    assert_eq!(columns, 2);
    assert_eq!(plan.total_frames, p.render_plan().unwrap().total_frames);
    // 카메라마다 그 카메라만 보이는 중첩 계획, 소리는 없다.
    let mut cameras: Vec<Vec<AssetId>> = plan
        .nests
        .iter()
        .map(|(_, inner)| sorted(inner.segments.iter().filter_map(|s| s.asset).collect()))
        .collect();
    cameras.sort();
    assert_eq!(cameras, [vec![ga], vec![na]]);
    assert!(plan.audio.iter().all(|lane| lane.segments.is_empty()));
    // 1280×720의 2×2 격자: 반 크기로 왼쪽 위와 오른쪽 위 칸(0.1 픽셀 단위의 가운데).
    let mut tiles: Vec<(i32, Option<(i32, i32)>)> = plan
        .stacks
        .iter()
        .flat_map(|stack| &stack.layers)
        .map(|layer| (layer.effects.scale, layer.effects.position))
        .collect();
    tiles.sort();
    tiles.dedup();
    assert_eq!(tiles, [(500, Some((3200, 1800))), (500, Some((9600, 1800)))]);
    // 멀티 카메라 클립이 없으면 격자도 없다.
    let (mut empty, _) = imported();
    assert!(empty.camera_grid(SeqFrame(0)).is_none());
    let _ = &mut empty;
}

fn make(p: &mut Project, items: &[AssetId], sync: SyncPoint) -> Result<AssetId, EditError> {
    p.apply(EditCommand::CreateMulticam {
        items: items.to_vec(),
        name: String::new(),
        sync,
        audio: MulticamAudio::Camera1,
    })?;
    Ok(p.sequences().last().unwrap().id())
}

#[test]
fn cameras_line_up_by_timecode_clip_markers_or_the_offsets_the_audio_found() {
    // 가는 01:00:00:00, 나는 2초 늦은 01:00:02:00에 녹화를 시작했다.
    let mut p = Project::new();
    for (name, tc) in [("가.mp4", "01:00:00:00"), ("나.mp4", "01:00:02:00")] {
        let mut info = media(name, true);
        info.timecode = Some(tc.into());
        p.apply(EditCommand::Import(info)).unwrap();
    }
    p.apply(EditCommand::Import(media("마이크.wav", false))).unwrap();
    let ids: Vec<AssetId> = p.assets().iter().map(|a| a.id).collect();
    let (ga, na, mic) = (ids[0], ids[1], ids[2]);
    let by_tc = make(&mut p, &[ga, na], SyncPoint::Timecode { ignore_hours: false }).unwrap();
    assert_eq!(lane(&p, by_tc, "V1"), [(0, 360, ga)]);
    assert_eq!(lane(&p, by_tc, "V2"), [(60, 420, na)]);
    // 타임코드가 없는 원본이 있으면 맞출 수 없다.
    assert_eq!(
        make(&mut p, &[ga, mic], SyncPoint::Timecode { ignore_hours: true }),
        Err(EditError::NoSyncPoint)
    );

    // 클립 마커: 가의 첫 마커 30, 나는 90.
    for (asset, frame) in [(ga, 30), (na, 90), (na, 200)] {
        p.apply(EditCommand::AddSourceMarker {
            asset,
            at: fps30().frame_to_tick(frame),
        })
        .unwrap();
    }
    let by_marker = make(&mut p, &[ga, na], SyncPoint::ClipMarkers).unwrap();
    assert_eq!(lane(&p, by_marker, "V1"), [(60, 420, ga)]);
    assert_eq!(lane(&p, by_marker, "V2"), [(0, 360, na)]);

    // 소리로 찾은 기준점: 나는 가보다 2초 늦게, 마이크는 1초 일찍 시작했다.
    let second = fps30().frame_to_tick(30).0;
    let found = vec![(ga.0, Tick(0)), (na.0, Tick(-2 * second)), (mic.0, Tick(second))];
    let by_audio = make(&mut p, &[ga, na, mic], SyncPoint::Audio(found)).unwrap();
    assert_eq!(lane(&p, by_audio, "V1"), [(30, 390, ga)]);
    assert_eq!(lane(&p, by_audio, "V2"), [(90, 450, na)]);
    assert_eq!(lane(&p, by_audio, "A3"), [(0, 360, mic)]);
}

#[test]
fn synchronize_moves_each_linked_group_to_the_reference() {
    let mut p = Project::new();
    for (name, tc) in [("가.mp4", "01:00:00:00"), ("나.mp4", "01:00:02:00")] {
        let mut info = media(name, true);
        info.timecode = Some(tc.into());
        p.apply(EditCommand::Import(info)).unwrap();
    }
    let ids: Vec<AssetId> = p.assets().iter().map(|a| a.id).collect();
    // 처음 가져온 가가 V1·A1의 0에 놓여 있다. 나를 V2·A2의 200에 놓는다.
    let seq = p.sequence().unwrap();
    let on = |name: &str| Some(PlaceTrack::Track(seq.tracks().find(|t| t.name == name).unwrap().id));
    let (video, audio) = (on("V2"), on("A2"));
    p.apply(EditCommand::Place {
        asset: ids[1],
        source_in: Tick(0),
        frames: 360,
        at: SeqFrame(200),
        video,
        audio,
        insert: false,
    })
    .unwrap();
    let seq_id = p.active_sequence().unwrap();
    let all: Vec<ClipId> = p.sequence().unwrap().clips().map(|c| c.id).collect();
    let (units, reference) = p.sequence().unwrap().sync_units(&all, false).unwrap();
    assert_eq!(units.len(), 2);
    assert_eq!(units[reference].members.len(), 2);
    p.apply(EditCommand::Synchronize {
        clips: all.clone(),
        point: SyncPoint::Timecode { ignore_hours: false },
    })
    .unwrap();
    // 기준(V1의 가)은 그대로, 나와 그 소리는 2초 뒤(60)로.
    assert_eq!(lane(&p, seq_id, "V1"), [(0, 360, ids[0])]);
    assert_eq!(lane(&p, seq_id, "V2"), [(60, 420, ids[1])]);
    assert_eq!(lane(&p, seq_id, "A2"), [(60, 420, ids[1])]);
    assert_eq!(p.history().last().unwrap().label, "동기화");
    // 이미 맞으면 바뀌지 않는다. 하나만 고르면 맞출 것이 없다.
    let again = EditCommand::Synchronize {
        clips: all.clone(),
        point: SyncPoint::Timecode { ignore_hours: false },
    };
    assert_eq!(p.apply(again), Err(EditError::Unchanged));
    let one = EditCommand::Synchronize {
        clips: all[..1].to_vec(),
        point: SyncPoint::InPoints,
    };
    assert_eq!(p.apply(one), Err(EditError::NothingToSync));
}

#[test]
fn flattening_puts_the_shown_cameras_clips_in_place() {
    let (mut p, [ga, na, mic]) = imported();
    let id = create(&mut p, &[ga, na, mic], MulticamAudio::SwitchAudio);
    edited(&mut p, id);
    // 카메라 1 → 2 → 1 → 2.
    for (at, angle) in [(100, 1), (200, 0), (300, 1)] {
        p.apply(EditCommand::CutToCamera {
            at: SeqFrame(at),
            angle,
        })
        .unwrap();
    }
    let seq_id = p.active_sequence().unwrap();
    let video: Vec<ClipId> = p.sequence().unwrap().video_tracks()[0]
        .clips()
        .iter()
        .map(|c| c.id)
        .collect();
    p.apply(EditCommand::FlattenMulticam { clips: video }).unwrap();
    let pieces = |asset| [(0, 100, ga), (100, 200, asset), (200, 300, ga), (300, 360, asset)];
    assert_eq!(lane(&p, seq_id, "V1"), pieces(na));
    // 소리: 오디오 전환이라 보이는 카메라의 소리가 A1에, 늘 들리는 마이크가 A2에.
    assert_eq!(lane(&p, seq_id, "A1"), pieces(na));
    assert_eq!(
        lane(&p, seq_id, "A2"),
        [(0, 100, mic), (100, 200, mic), (200, 300, mic), (300, 360, mic)]
    );
    // 같은 자리의 영상과 소리 조각은 연결돼 있고, 조각마다 따로다(같은 카메라라도). 렌더 계획은 이제 중첩 없이
    // 원본을 읽는다.
    let seq = p.sequence().unwrap();
    let link = |track: usize, kind: &str| {
        let t = if kind == "V" {
            &seq.video_tracks()[track]
        } else {
            &seq.audio_tracks()[track]
        };
        t.clips().iter().map(|c| c.link).collect::<Vec<_>>()
    };
    assert_eq!(link(0, "V"), link(0, "A"));
    assert!(link(0, "V").iter().all(Option::is_some));
    assert_ne!(link(0, "V")[0], link(0, "V")[2]);
    assert_ne!(link(0, "V")[1], link(0, "V")[3]);
    assert!(p.render_plan().unwrap().nests.is_empty());
    assert_eq!(p.history().last().unwrap().label, "멀티카메라 클립 펼치기");
    p.undo();
    assert_eq!(lane(&p, seq_id, "V1").len(), 4);
    assert!(lane(&p, seq_id, "V1").iter().all(|(_, _, asset)| *asset == id));
}

#[test]
fn edited_cameras_keep_their_names_and_hidden_ones_leave_the_grid() {
    let (mut p, [ga, na, _]) = imported();
    let id = create(&mut p, &[ga, na], MulticamAudio::Camera1);
    edited(&mut p, id);
    p.apply(EditCommand::EditCameras {
        sequence: id,
        cameras: vec![("와이드".into(), true), (String::new(), false)],
        audio: MulticamAudio::AllCameras,
    })
    .unwrap();
    let source = p.sequence_by_id(id).unwrap().multicam().unwrap();
    let names: Vec<(&str, bool)> = source.cameras.iter().map(|c| (c.name.as_str(), c.enabled)).collect();
    assert_eq!(names, [("와이드", true), ("나.mp4", false)]);
    assert_eq!(source.audio, MulticamAudio::AllCameras);
    assert_eq!(source.shown(), [0]);
    // 격자에는 켠 카메라만 칸을 차지한다.
    let (plan, columns) = p.camera_grid(SeqFrame(10)).unwrap();
    assert_eq!(columns, 1);
    assert_eq!(plan.nests.len(), 1);
    // 모두 끌 수는 없다.
    let none = EditCommand::EditCameras {
        sequence: id,
        cameras: vec![(String::new(), false), (String::new(), false)],
        audio: MulticamAudio::Camera1,
    };
    assert_eq!(p.apply(none), Err(EditError::NoSuchCamera));
    // 저장했다 읽어도 같다.
    let back = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(
        back.sequence_by_id(id).unwrap().multicam(),
        p.sequence_by_id(id).unwrap().multicam()
    );
}

#[test]
fn a_duplicated_multicam_source_points_its_cameras_at_its_own_tracks() {
    let (mut p, [ga, na, _]) = imported();
    let source = create(&mut p, &[ga, na], MulticamAudio::Camera1);
    p.apply(EditCommand::DuplicateItems { items: vec![source] }).unwrap();
    let copy = p.sequences().last().unwrap();
    assert_ne!(copy.id(), source);
    let tracks: Vec<_> = copy.tracks().map(|t| t.id).collect();
    let cameras = &copy.multicam().unwrap().cameras;
    assert_eq!(cameras.len(), 2);
    for camera in cameras {
        assert!(tracks.contains(&camera.video), "{camera:?}");
        assert!(camera.audio.iter().all(|a| tracks.contains(a)), "{camera:?}");
    }
}

#[test]
fn a_timecode_out_of_range_is_not_a_sync_point() {
    assert_eq!(
        katarina_core::parse_timecode("23:59:59:29"),
        Some((23, 59, 59, 29, false))
    );
    assert_eq!(katarina_core::parse_timecode("99999999999999:00:00:00"), None);
    assert_eq!(katarina_core::parse_timecode("01:00:00:99999999999"), None);
    // 파일의 엉뚱한 태그는 시간이 넘치지 않고 맞출 수 없는 원본이 된다.
    let mut p = Project::new();
    for (name, tc) in [("가.mp4", "01:00:00:00"), ("나.mp4", "99999999999999:00:00:00")] {
        let mut info = media(name, true);
        info.timecode = Some(tc.into());
        p.apply(EditCommand::Import(info)).unwrap();
    }
    let ids: Vec<AssetId> = p.assets().iter().map(|a| a.id).collect();
    assert_eq!(
        make(&mut p, &ids, SyncPoint::Timecode { ignore_hours: false }),
        Err(EditError::NoSyncPoint)
    );
}
