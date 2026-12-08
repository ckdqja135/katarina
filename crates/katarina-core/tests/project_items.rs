//! 프로젝트 항목 명령: 이름 바꾸기, 복제, 지우기, 하위 시퀀스 만들기.

use std::collections::HashSet;
use std::path::PathBuf;

use katarina_core::{
    AssetId, AudioStreamInfo, ClipId, EditCommand, EditError, FrameRate, MediaInfo, MediaKind, PlaceTrack, Project,
    SeqFrame, Sequence, Tick, TrackChange, TransitionKind, VideoStreamInfo,
};
use katarina_core::{MarkerOwner, Marks};

fn fps30() -> FrameRate {
    FrameRate::new(30, 1).unwrap()
}

/// 12초(360프레임) 영상 "해변"을 V1·A1에 놓은 프로젝트.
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
    };
    let mut p = Project::new();
    p.apply(EditCommand::Import(info)).unwrap();
    p
}

/// 해변을 120·240에서 나누고 두 편집점에 교차 디졸브를 놓는다.
fn cut_in_three(p: &mut Project) {
    p.apply(EditCommand::AddEdit { at: SeqFrame(120) }).unwrap();
    p.apply(EditCommand::AddEdit { at: SeqFrame(240) }).unwrap();
    for at in [121, 241] {
        p.apply(EditCommand::ApplyTransition {
            kind: TransitionKind::CrossDissolve,
            at: SeqFrame(at),
            clips: Vec::new(),
        })
        .unwrap();
    }
}

/// 트랙의 클립 배치: (시작, 끝, 원본 번호).
fn lane_in(seq: &Sequence, name: &str) -> Vec<(i64, i64, u64)> {
    let t = seq.tracks().find(|t| t.name == name).unwrap();
    t.clips().iter().map(|c| (c.start.0, c.end().0, c.asset.0)).collect()
}

fn ids_in(seq: &Sequence, name: &str) -> Vec<ClipId> {
    let t = seq.tracks().find(|t| t.name == name).unwrap();
    t.clips().iter().map(|c| c.id).collect()
}

fn sequence(p: &Project, name: &str) -> Sequence {
    p.sequences().find(|s| s.name == name).unwrap().clone()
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

/// 보는 시퀀스의 V1·A1 `at`에 원본의 `[0, frames)`를 놓는다.
fn place(p: &mut Project, asset: AssetId, frames: i64, at: i64) {
    let seq = p.sequence().unwrap();
    let on = |name: &str| Some(PlaceTrack::Track(seq.tracks().find(|t| t.name == name).unwrap().id));
    let (video, audio) = (on("V1"), on("A1"));
    p.apply(EditCommand::Place {
        asset,
        source_in: Tick(0),
        frames,
        at: SeqFrame(at),
        video,
        audio,
        insert: false,
    })
    .unwrap();
}

#[test]
fn every_kind_of_item_can_be_renamed_and_undo_brings_the_old_name_back() {
    let mut p = loaded();
    let file = p.assets()[0].id;
    let seq = p.active_sequence().unwrap();
    let rename = |p: &mut Project, item, name: &str| {
        p.apply(EditCommand::RenameItem {
            item,
            name: name.into(),
        })
    };
    rename(&mut p, file, "  바다 ").unwrap();
    rename(&mut p, seq, "본편").unwrap();
    assert_eq!(p.assets()[0].name(), "바다");
    assert_eq!(p.sequence().unwrap().name, "본편");
    // 시퀀스를 원본처럼 본 이름(중첩 클립과 프로젝트 패널)도 바뀐다.
    assert_eq!(p.asset(seq).unwrap().name(), "본편");
    assert_eq!(rename(&mut p, file, " "), Err(EditError::EmptyName));
    assert_eq!(rename(&mut p, file, "바다"), Err(EditError::Unchanged));
    assert_eq!(
        rename(&mut p, AssetId(999), "x"),
        Err(EditError::UnknownAsset(AssetId(999)))
    );
    assert_eq!(p.history().last().unwrap().label, "이름 바꾸기");
    p.undo();
    p.undo();
    assert_eq!(p.assets()[0].name(), "해변.mp4");
    assert_eq!(p.sequence().unwrap().name, "시퀀스 01");
}

#[test]
fn a_duplicated_sequence_is_a_whole_copy_with_numbers_of_its_own() {
    let mut p = loaded();
    cut_in_three(&mut p);
    p.apply(EditCommand::AddMarker { at: SeqFrame(30) }).unwrap();
    let original = p.sequence().unwrap().clone();
    p.apply(EditCommand::DuplicateItems {
        items: vec![original.id()],
    })
    .unwrap();
    let copy = sequence(&p, "시퀀스 01 복사본");
    // 보는 시퀀스는 그대로다.
    assert_eq!(p.active_sequence(), Some(original.id()));
    assert_ne!(copy.id(), original.id());
    for track in ["V1", "A1"] {
        assert_eq!(lane_in(&copy, track), lane_in(&original, track));
    }
    assert_eq!(copy.markers().len(), 1);
    assert_ne!(copy.markers()[0].id, original.markers()[0].id);
    // 클립·트랙·연결·전환 번호는 모두 새것이고, 전환과 연결은 사본 안의 클립을 가리킨다.
    let old: HashSet<ClipId> = original.clips().map(|c| c.id).collect();
    assert!(copy.clips().all(|c| !old.contains(&c.id)));
    assert!(copy.tracks().all(|t| original.tracks().all(|o| o.id != t.id)));
    let (v1, a1) = (ids_in(&copy, "V1"), ids_in(&copy, "A1"));
    let link = |id| copy.clip(id).unwrap().1.link;
    assert!(link(v1[0]).is_some());
    assert_eq!(link(v1[0]), link(a1[0]));
    assert_ne!(link(v1[0]), link(v1[1]));
    assert!(original.clips().all(|c| c.link != link(v1[0])));
    let dissolves = copy.video_tracks()[0].transitions();
    assert_eq!(dissolves.len(), 2);
    assert_eq!((dissolves[0].from, dissolves[0].to), (Some(v1[0]), Some(v1[1])));
    assert_ne!(dissolves[0].id, original.video_tracks()[0].transitions()[0].id);

    // 사본을 고쳐도 원래 시퀀스는 그대로다.
    p.open_sequence(copy.id());
    p.apply(EditCommand::AddEdit { at: SeqFrame(60) }).unwrap();
    assert_eq!(sequence(&p, "시퀀스 01").clips().count(), original.clips().count());
}

#[test]
fn a_duplicated_file_keeps_its_marks_and_markers() {
    let mut p = loaded();
    let file = p.assets()[0].id;
    let marks = Marks {
        mark_in: Some(Tick(1000)),
        mark_out: Some(Tick(5000)),
    };
    p.apply(EditCommand::SourceMarks { asset: file, marks }).unwrap();
    p.apply(EditCommand::AddSourceMarker {
        asset: file,
        at: Tick(2000),
    })
    .unwrap();
    p.apply(EditCommand::DuplicateItems { items: vec![file] }).unwrap();
    let copy = p.assets()[1].clone();
    assert_eq!(copy.name(), "해변.mp4 복사본");
    assert_eq!(copy.info, p.assets()[0].info);
    assert_eq!(p.source_marks(copy.id), marks);
    let markers = p.markers_of(MarkerOwner::Source(copy.id)).unwrap();
    assert_eq!(markers.len(), 1);
    assert_ne!(markers[0].id, p.markers_of(MarkerOwner::Source(file)).unwrap()[0].id);
    assert_eq!(p.history().last().unwrap().label, "복제");
}

#[test]
fn clearing_an_item_takes_its_clips_out_of_every_sequence_until_undone() {
    let mut p = loaded();
    let file = p.assets()[0].id;
    let first = p.active_sequence().unwrap();
    // 두 번째 시퀀스: 해변과 첫 시퀀스(중첩)를 놓는다.
    let second = new_sequence(&mut p, "모음");
    place(&mut p, file, 60, 0);
    place(&mut p, first, 60, 60);
    assert_eq!(p.sequence().unwrap().clips().count(), 4);

    // 첫 시퀀스를 지우면 탭이 닫히고 그것을 품은 클립이 빠진다.
    p.apply(EditCommand::ClearItems { items: vec![first] }).unwrap();
    assert!(p.sequence_by_id(first).is_none());
    assert_eq!(p.open_sequences(), [second]);
    assert_eq!(lane_in(p.sequence().unwrap(), "V1"), [(0, 60, file.0)]);
    // 원본을 지우면 그 클립도 빠진다.
    p.apply(EditCommand::ClearItems { items: vec![file] }).unwrap();
    assert!(p.assets().is_empty());
    assert_eq!(p.sequence().unwrap().clips().count(), 0);
    assert_eq!(
        p.apply(EditCommand::ClearItems { items: vec![file] }),
        Err(EditError::UnknownAsset(file))
    );

    p.undo();
    p.undo();
    assert_eq!(p.assets().len(), 1);
    assert!(p.open_sequences().contains(&first));
    assert_eq!(sequence(&p, "모음").clips().count(), 4);
    assert_eq!(sequence(&p, "시퀀스 01").clips().count(), 2);
}

#[test]
fn a_subsequence_copies_the_chosen_clips_and_leaves_the_sequence_alone() {
    let mut p = loaded();
    cut_in_three(&mut p);
    let file = p.assets()[0].id.0;
    let before = p.sequence().unwrap().clone();
    let middle = ids_in(&before, "V1")[1];
    p.apply(EditCommand::MakeSubsequence { clips: vec![middle] }).unwrap();
    assert_eq!(p.sequence().unwrap(), &before);
    let sub = sequence(&p, "시퀀스 01_Sub_01");
    assert_ne!(p.active_sequence(), Some(sub.id()));
    // 연결된 소리도 함께, 0에서 시작한다. 고르지 않은 클립과의 전환은 오지 않는다.
    assert_eq!(lane_in(&sub, "V1"), [(0, 120, file)]);
    assert_eq!(lane_in(&sub, "A1"), [(0, 120, file)]);
    assert_eq!(sub.output(), before.output());
    assert_eq!(
        (sub.video_tracks().len(), sub.audio_tracks().len()),
        (before.video_tracks().len(), before.audio_tracks().len())
    );
    assert!(sub.video_tracks()[0].transitions().is_empty());
    let (v, a) = (ids_in(&sub, "V1")[0], ids_in(&sub, "A1")[0]);
    assert!(!before.clips().any(|c| c.id == v || c.id == a));
    assert_eq!(sub.clip(v).unwrap().1.link, sub.clip(a).unwrap().1.link);
    assert!(sub.clip(v).unwrap().1.link.is_some());

    // 두 클립과 그 사이의 전환, 다음 이름.
    let both = ids_in(&before, "V1")[..2].to_vec();
    p.apply(EditCommand::MakeSubsequence { clips: both }).unwrap();
    let sub = sequence(&p, "시퀀스 01_Sub_02");
    assert_eq!(lane_in(&sub, "V1"), [(0, 120, file), (120, 240, file)]);
    assert_eq!(sub.video_tracks()[0].transitions().len(), 1);
    assert_eq!(p.history().last().unwrap().label, "하위 시퀀스 만들기");
}

#[test]
fn without_a_selection_a_subsequence_is_the_targeted_tracks_between_in_and_out() {
    let mut p = loaded();
    let file = p.assets()[0].id.0;
    assert_eq!(
        p.apply(EditCommand::MakeSubsequence { clips: Vec::new() }),
        Err(EditError::NothingSelected)
    );
    p.apply(EditCommand::SequenceMarks(Marks {
        mark_in: Some(SeqFrame(60)),
        mark_out: Some(SeqFrame(179)),
    }))
    .unwrap();
    let a1 = p.sequence().unwrap().audio_tracks()[0].id;
    p.apply(EditCommand::Track {
        track: a1,
        change: TrackChange::Target(false),
    })
    .unwrap();
    p.apply(EditCommand::MakeSubsequence { clips: Vec::new() }).unwrap();
    let sub = sequence(&p, "시퀀스 01_Sub_01");
    assert_eq!(lane_in(&sub, "V1"), [(0, 120, file)]);
    assert_eq!(sub.clips().next().unwrap().source_in, fps30().frame_to_tick(60));
    assert!(lane_in(&sub, "A1").is_empty());
    // 표시 구간 밖의 클립만 고르면 복사할 것이 없다(A1도 대상으로 되돌려 함께 나눈다).
    p.apply(EditCommand::Track {
        track: a1,
        change: TrackChange::Target(true),
    })
    .unwrap();
    p.apply(EditCommand::SequenceMarks(Marks {
        mark_in: Some(SeqFrame(300)),
        mark_out: Some(SeqFrame(320)),
    }))
    .unwrap();
    p.apply(EditCommand::AddEdit { at: SeqFrame(100) }).unwrap();
    let first = ids_in(p.sequence().unwrap(), "V1")[0];
    assert_eq!(
        p.apply(EditCommand::MakeSubsequence { clips: vec![first] }),
        Err(EditError::NothingSelected)
    );
}
