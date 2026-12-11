//! 프로젝트 항목 명령: 이름 바꾸기, 복제, 지우기, 빈, 하위 시퀀스 만들기.

use std::collections::HashSet;
use std::path::PathBuf;

use katarina_core::{
    AssetId, AudioStreamInfo, ClipId, ColorSpace, Edge, EditCommand, EditError, FrameRate, Hdr, MediaInfo, MediaKind,
    PlaceTrack, Project, SeqFrame, Sequence, Subclip, Tick, TrackChange, TransitionKind, VideoStreamInfo,
};
use katarina_core::{MarkerOwner, Marks, NEW_BIN_NAME, ProjectFileError};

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
        timecode: None,
        synthetic: None,
        identity: None,
        image_sequence: None,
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

fn new_bin(p: &mut Project) -> AssetId {
    p.apply(EditCommand::NewBin).unwrap();
    p.bins().last().unwrap().id
}

fn move_to(p: &mut Project, items: &[AssetId], bin: Option<AssetId>) -> Result<(), EditError> {
    p.apply(EditCommand::MoveToBin {
        items: items.to_vec(),
        bin,
    })
}

#[test]
fn new_items_go_into_the_bin_the_project_panel_shows() {
    let mut p = loaded();
    let film = new_bin(&mut p);
    assert_eq!(p.bins()[0].name, NEW_BIN_NAME);
    assert_eq!(p.history().last().unwrap().label, "새 빈");
    assert_eq!(p.bin_of(film), None);
    assert!(!p.show_bin(Some(AssetId(999))));
    assert!(p.show_bin(Some(film)));
    // 보는 빈 안에 새 빈과 새 시퀀스가 생긴다.
    let inner = new_bin(&mut p);
    let seq = new_sequence(&mut p, "본편");
    assert_eq!(p.bin_of(inner), Some(film));
    assert_eq!(p.bin_of(seq), Some(film));
    assert!(p.show_bin(Some(inner)));
    p.apply(EditCommand::DuplicateItems { items: vec![seq] }).unwrap();
    let copy = p.sequences().last().unwrap().id();
    assert_eq!(p.bin_of(copy), Some(inner));
    assert!(p.is_under(copy, Some(film)));
    assert!(p.is_under(copy, None));
    assert!(!p.is_under(seq, Some(inner)));
    let path: Vec<AssetId> = p.bin_path(inner).iter().map(|b| b.id).collect();
    assert_eq!(path, [film, inner]);
    // 빈 만들기를 되돌리면 보던 빈은 맨 위로 돌아간다.
    p.undo();
    p.undo();
    assert_eq!(p.shown_bin(), Some(inner));
    p.undo();
    p.undo();
    assert_eq!(p.shown_bin(), None);
    // 맨 위에서 만든 것은 맨 위에 있다.
    let seq = new_sequence(&mut p, "예고편");
    assert_eq!(p.bin_of(seq), None);
}

#[test]
fn items_move_between_bins_but_a_bin_never_goes_inside_itself() {
    let mut p = loaded();
    let file = p.assets()[0].id;
    let (a, b) = (new_bin(&mut p), new_bin(&mut p));
    move_to(&mut p, &[file], Some(a)).unwrap();
    assert_eq!(p.history().last().unwrap().label, "빈으로 이동");
    assert_eq!(p.bin_of(file), Some(a));
    assert_eq!(move_to(&mut p, &[file], Some(a)), Err(EditError::Unchanged));
    move_to(&mut p, &[b], Some(a)).unwrap();
    assert_eq!(move_to(&mut p, &[a], Some(b)), Err(EditError::BinInsideItself));
    assert_eq!(move_to(&mut p, &[a], Some(a)), Err(EditError::BinInsideItself));
    assert_eq!(move_to(&mut p, &[file], Some(file)), Err(EditError::UnknownAsset(file)));
    move_to(&mut p, &[file, b], None).unwrap();
    assert_eq!((p.bin_of(file), p.bin_of(b)), (None, None));
    // 빈은 이름을 바꿀 수 있지만 복제하지는 않는다.
    p.apply(EditCommand::RenameItem {
        item: a,
        name: "촬영본".into(),
    })
    .unwrap();
    assert_eq!(p.bins()[0].name, "촬영본");
    assert_eq!(
        p.apply(EditCommand::DuplicateItems { items: vec![a] }),
        Err(EditError::UnknownAsset(a))
    );
}

#[test]
fn clearing_a_bin_clears_everything_inside_it_until_undone() {
    let mut p = loaded();
    let file = p.assets()[0].id;
    let first = p.active_sequence().unwrap();
    let outer = new_bin(&mut p);
    let inner = new_bin(&mut p);
    let other = new_sequence(&mut p, "남는 시퀀스");
    place(&mut p, file, 60, 0);
    move_to(&mut p, &[inner, file], Some(outer)).unwrap();
    move_to(&mut p, &[first], Some(inner)).unwrap();
    assert_eq!(p.with_contents(&[outer]).len(), 4);
    assert!(p.show_bin(Some(inner)));

    p.apply(EditCommand::ClearItems { items: vec![outer] }).unwrap();
    assert!(p.bins().is_empty());
    assert!(p.assets().is_empty());
    assert_eq!(p.sequences().map(|s| s.id()).collect::<Vec<_>>(), [other]);
    assert_eq!(p.sequence().unwrap().clips().count(), 0);
    assert_eq!(p.shown_bin(), None);

    p.undo();
    assert_eq!(p.bins().len(), 2);
    assert_eq!(p.bin_of(first), Some(inner));
    assert_eq!(p.bin_of(file), Some(outer));
    assert_eq!(sequence(&p, "남는 시퀀스").clips().count(), 2);
}

#[test]
fn bins_are_saved_and_a_damaged_bin_list_is_caught() {
    let mut p = loaded();
    let file = p.assets()[0].id;
    let (a, b) = (new_bin(&mut p), new_bin(&mut p));
    move_to(&mut p, &[file, b], Some(a)).unwrap();
    let opened = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(opened.bins(), p.bins());
    assert_eq!((opened.bin_of(file), opened.bin_of(b)), (Some(a), Some(a)));
    // 새로 만드는 번호는 빈 번호와 겹치지 않는다.
    let mut opened = opened;
    let c = new_bin(&mut opened);
    assert!(![a, b, file].contains(&c));

    let mut json: serde_json::Value = serde_json::from_str(&p.to_json()).unwrap();
    let placed = json["document"]["placed"].as_object_mut().unwrap();
    // 없는 항목을 가리키는 자리는 버린다.
    placed.insert("999".into(), serde_json::json!(a.0));
    let opened = Project::from_json(&json.to_string()).unwrap();
    assert_eq!(opened.bin_of(AssetId(999)), None);
    assert_eq!(opened.bin_of(file), Some(a));
    // 빈이 자기 안에 들면 망가진 파일이다.
    let placed = json["document"]["placed"].as_object_mut().unwrap();
    placed.insert(a.0.to_string(), serde_json::json!(b.0));
    assert!(matches!(
        Project::from_json(&json.to_string()),
        Err(ProjectFileError::Damaged(_))
    ));
}

#[test]
fn a_search_bin_is_a_saved_query_that_undo_and_the_file_keep() {
    use katarina_core::{FindOp, FindQuery, FindRow};
    let mut p = loaded();
    let query = |text: &str| FindQuery {
        rows: vec![FindRow {
            column: "name".into(),
            op: FindOp::Contains,
            text: text.into(),
        }],
        match_all: true,
        case_sensitive: false,
    };
    // 찾을 글자가 없으면 만들지 않는다.
    assert_eq!(
        p.apply(EditCommand::NewSearchBin {
            name: "빈 이름".into(),
            query: query(""),
        }),
        Err(EditError::EmptySearch)
    );
    // 이름이 비면 찾을 글자가 이름이다.
    p.apply(EditCommand::NewSearchBin {
        name: " ".into(),
        query: query("해변"),
    })
    .unwrap();
    p.apply(EditCommand::NewSearchBin {
        name: "인터뷰 모음".into(),
        query: query("인터뷰"),
    })
    .unwrap();
    let names: Vec<&str> = p.search_bins().iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["해변", "인터뷰 모음"]);
    let first = p.search_bins()[0].clone();
    assert_eq!(first.query, query("해변"));
    // 검색 빈은 빈이 아니다: 항목을 그 안으로 옮길 수 없다.
    let file = p.assets()[0].id;
    assert!(
        p.apply(EditCommand::MoveToBin {
            items: vec![file],
            bin: Some(first.id),
        })
        .is_err()
    );
    // 파일에 남고, 새 번호는 겹치지 않는다.
    let mut opened = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(opened.search_bins(), p.search_bins());
    let bin = new_bin(&mut opened);
    assert!(p.search_bins().iter().all(|b| b.id != bin));

    p.apply(EditCommand::DeleteSearchBin { bin: first.id }).unwrap();
    assert_eq!(p.search_bins().len(), 1);
    assert_eq!(
        p.apply(EditCommand::DeleteSearchBin { bin: first.id }),
        Err(EditError::UnknownAsset(first.id))
    );
    assert_eq!(p.undo(), Some("검색 빈 삭제"));
    assert_eq!(p.search_bins()[0], first);
    assert_eq!(p.undo(), Some("새 검색 빈"));
    assert_eq!(p.search_bins(), [first]);
}

#[test]
fn project_settings_change_as_one_undoable_step_and_stay_in_the_file() {
    use katarina_core::{IngestAction, ProjectSettings, TimeDisplay};
    let mut p = loaded();
    assert_eq!(*p.settings(), ProjectSettings::default());
    let mut settings = ProjectSettings {
        video_display: TimeDisplay::Frames,
        title_safe: (75.0, 15.0),
        ..ProjectSettings::default()
    };
    settings.scratch.video_previews = Some("/빠른 디스크/미리 보기".into());
    settings.ingest.enabled = true;
    settings.ingest.action = IngestAction::Copy;
    p.apply(EditCommand::SetProjectSettings {
        settings: Box::new(settings.clone()),
    })
    .unwrap();
    // 받을 수 없는 값은 맞춘다(세이프 영역은 50 %까지).
    assert_eq!(p.settings().title_safe, (50.0, 15.0));
    assert_eq!(p.settings().video_display, TimeDisplay::Frames);
    // 같은 값이면 편집이 아니다.
    assert_eq!(
        p.apply(EditCommand::SetProjectSettings {
            settings: Box::new(p.settings().clone()),
        }),
        Err(EditError::Unchanged)
    );
    let opened = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(opened.settings(), p.settings());
    assert_eq!(p.undo(), Some("프로젝트 설정"));
    assert_eq!(*p.settings(), ProjectSettings::default());
    // 설정이 없는 예전 파일은 기본값으로 읽는다.
    let mut json: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
    json["document"].as_object_mut().unwrap().remove("settings");
    let old = Project::from_json(&json.to_string()).unwrap();
    assert_eq!(*old.settings(), ProjectSettings::default());
}

#[test]
fn labels_go_on_items_and_clips_and_clips_fall_back_to_their_item() {
    use katarina_core::Label;
    let mut p = loaded();
    let file = p.assets()[0].id;
    let clip = p.sequence().unwrap().clips().next().unwrap().clone();
    // 기본 레이블: 영상과 소리가 다 있는 원본은 Iris, 클립은 원본을 따른다.
    assert_eq!(p.item_label(file), Label::Iris);
    assert_eq!(p.clip_label(&clip), Label::Iris);
    p.apply(EditCommand::SetLabel {
        items: vec![file],
        clips: Vec::new(),
        label: Label::Mango,
    })
    .unwrap();
    assert_eq!(p.item_label(file), Label::Mango);
    assert_eq!(p.clip_label(&clip), Label::Mango);
    // 클립에 붙인 레이블은 그 클립에만.
    p.apply(EditCommand::SetLabel {
        items: Vec::new(),
        clips: vec![clip.id],
        label: Label::Teal,
    })
    .unwrap();
    let seq = p.sequence().unwrap();
    let labels: Vec<Label> = seq.clips().map(|c| p.clip_label(c)).collect();
    assert_eq!(labels.iter().filter(|l| **l == Label::Teal).count(), 1);
    assert!(labels.contains(&Label::Mango));
    assert_eq!(p.history().last().unwrap().label, "레이블");
    assert_eq!(
        p.apply(EditCommand::SetLabel {
            items: Vec::new(),
            clips: vec![clip.id],
            label: Label::Teal,
        }),
        Err(EditError::Unchanged)
    );
    // 저장했다 다시 읽어도 그대로이고, 되돌리면 원래 색이다.
    let saved = p.to_json();
    let back = Project::from_json(&saved).unwrap();
    assert_eq!(back.item_label(file), Label::Mango);
    p.undo();
    p.undo();
    assert_eq!(p.item_label(file), Label::Iris);
}

#[test]
fn removing_unused_items_keeps_what_any_sequence_uses() {
    let mut p = loaded();
    let used = p.assets()[0].id;
    p.apply(EditCommand::DuplicateItems { items: vec![used] }).unwrap();
    let unused = p.assets()[1].id;
    p.apply(EditCommand::RemoveUnused).unwrap();
    let ids: Vec<AssetId> = p.assets().iter().map(|a| a.id).collect();
    assert_eq!(ids, vec![used]);
    assert!(p.asset(unused).is_none());
    assert_eq!(p.apply(EditCommand::RemoveUnused), Err(EditError::Unchanged));
    p.undo();
    assert!(p.asset(unused).is_some());
}

#[test]
fn duplicates_are_merged_into_the_oldest_item_and_their_clips_follow() {
    let mut p = loaded();
    let first = p.assets()[0].id;
    p.apply(EditCommand::AddSourceMarker {
        asset: first,
        at: Tick(1000),
    })
    .unwrap();
    p.apply(EditCommand::DuplicateItems { items: vec![first] }).unwrap();
    let copy = p.assets()[1].id;
    p.apply(EditCommand::AddSourceMarker {
        asset: copy,
        at: Tick(3000),
    })
    .unwrap();
    place(&mut p, copy, 30, 400);
    p.apply(EditCommand::ConsolidateDuplicates).unwrap();
    assert_eq!(p.assets().len(), 1);
    let seq = p.sequence().unwrap();
    assert!(seq.clips().all(|c| c.asset == first));
    assert_eq!(seq.clips().count(), 4);
    // 같은 자리의 마커는 하나만 남고 복사본에만 있던 마커는 옮겨 온다.
    let at: Vec<Tick> = p
        .markers_of(MarkerOwner::Source(first))
        .unwrap()
        .iter()
        .map(|m| m.at)
        .collect();
    assert_eq!(at, vec![Tick(1000), Tick(3000)]);
    assert_eq!(p.apply(EditCommand::ConsolidateDuplicates), Err(EditError::Unchanged));
    p.undo();
    assert_eq!(p.assets().len(), 2);
    assert!(p.sequence().unwrap().clips().any(|c| c.asset == copy));
}

#[test]
fn ripple_delete_head_frame_cuts_the_linked_clips_up_to_the_playhead() {
    let mut p = loaded();
    p.apply(EditCommand::AddEdit { at: SeqFrame(120) }).unwrap();
    let seq = p.sequence().unwrap();
    let second = ids_in(seq, "V1")[1];
    // 재생 헤드 150: 두 번째 클립(120–360)의 앞 30프레임을 지우고 당긴다. 연결된 소리도 함께.
    p.apply(EditCommand::RippleDeleteHead {
        clips: vec![second],
        at: SeqFrame(150),
    })
    .unwrap();
    let seq = p.sequence().unwrap();
    assert_eq!(
        lane_in(seq, "V1").iter().map(|c| (c.0, c.1)).collect::<Vec<_>>(),
        [(0, 120), (120, 330)]
    );
    assert_eq!(
        lane_in(seq, "A1").iter().map(|c| (c.0, c.1)).collect::<Vec<_>>(),
        [(0, 120), (120, 330)]
    );
    assert_eq!(p.history().last().unwrap().label, "앞 프레임 리플 삭제");
    // 재생 헤드가 클립 시작이나 그 앞이면 할 수 없다.
    let seq = p.sequence().unwrap();
    let second = ids_in(seq, "V1")[1];
    assert_eq!(
        p.apply(EditCommand::RippleDeleteHead {
            clips: vec![second],
            at: SeqFrame(120),
        }),
        Err(EditError::PlayheadBeforeClip)
    );
    // 재생 헤드가 클립 끝을 지나면 클립을 통째로 리플 삭제한다.
    let first = ids_in(p.sequence().unwrap(), "V1")[0];
    p.apply(EditCommand::RippleDeleteHead {
        clips: vec![first],
        at: SeqFrame(200),
    })
    .unwrap();
    let seq = p.sequence().unwrap();
    assert_eq!(
        lane_in(seq, "V1").iter().map(|c| (c.0, c.1)).collect::<Vec<_>>(),
        [(0, 210)]
    );
}

#[test]
fn grouped_clips_select_together_and_their_copies_form_a_group_of_their_own() {
    let mut p = loaded();
    p.apply(EditCommand::AddEdit { at: SeqFrame(120) }).unwrap();
    let seq = p.sequence().unwrap();
    let (v, a) = (ids_in(seq, "V1"), ids_in(seq, "A1"));
    p.apply(EditCommand::Group {
        clips: vec![v[0], v[1]],
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "그룹");
    let seq = p.sequence().unwrap();
    // 그룹의 한 클립은 그룹과(연결 선택이면) 그 연결 클립을 데려온다. 연결 클립도 그룹을 데려온다.
    let mut all = seq.grouped(&[v[0]], true);
    all.sort();
    let mut expected = vec![v[0], v[1], a[0], a[1]];
    expected.sort();
    assert_eq!(all, expected);
    assert_eq!(seq.grouped(&[a[1]], true).len(), 4);
    assert_eq!(seq.grouped(&[v[0]], false).len(), 2);
    // 복사해 붙인 사본은 새 그룹이다.
    let clipboard = seq.copy(&[v[0], v[1]]);
    p.apply(EditCommand::Paste {
        clipboard,
        at: SeqFrame(400),
        insert: false,
    })
    .unwrap();
    let seq = p.sequence().unwrap();
    let copies: Vec<ClipId> = ids_in(seq, "V1").into_iter().filter(|c| !v.contains(c)).collect();
    assert_eq!(copies.len(), 2);
    let group = |c: ClipId| seq.clip(c).unwrap().1.group;
    assert!(group(copies[0]).is_some() && group(copies[0]) == group(copies[1]));
    assert_ne!(group(copies[0]), group(v[0]));
    assert_eq!(seq.grouped(&[copies[0]], false), copies);
    // 그룹 해제하면 따로 골라진다.
    p.apply(EditCommand::Ungroup { clips: vec![v[0]] }).unwrap();
    let seq = p.sequence().unwrap();
    assert_eq!(seq.grouped(&[v[0]], false), [v[0]]);
    assert_eq!(
        p.apply(EditCommand::Ungroup { clips: vec![v[0]] }),
        Err(EditError::Unchanged)
    );
}

#[test]
fn a_clip_is_replaced_from_another_item_keeping_its_place_and_length() {
    let mut p = loaded();
    let file = p.assets()[0].id;
    p.apply(EditCommand::DuplicateItems { items: vec![file] }).unwrap();
    let other = p.assets()[1].id;
    p.apply(EditCommand::AddEdit { at: SeqFrame(120) }).unwrap();
    let seq = p.sequence().unwrap();
    let second = ids_in(seq, "V1")[1];
    // 시작 표시 1초부터 읽는다. 연결된 소리도 바뀐다.
    p.apply(EditCommand::ReplaceWithClip {
        clips: vec![second],
        item: other,
        source_in: fps30().frame_to_tick(30),
        matched: None,
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "클립으로 바꾸기");
    let seq = p.sequence().unwrap();
    for name in ["V1", "A1"] {
        let clip = seq.tracks().find(|t| t.name == name).unwrap().clips()[1].clone();
        assert_eq!((clip.asset, clip.start, clip.frames), (other, SeqFrame(120), 240));
        assert_eq!(clip.source_in, fps30().frame_to_tick(30));
    }
    // 프레임 일치: 재생 헤드 150에 원본 3초가 보이게(클립 시작 120 → 원본 2초부터).
    p.apply(EditCommand::ReplaceWithClip {
        clips: vec![second],
        item: file,
        source_in: Tick(0),
        matched: Some((fps30().frame_to_tick(90), SeqFrame(150))),
    })
    .unwrap();
    let clip = p.sequence().unwrap().clip(second).unwrap().1.clone();
    assert_eq!((clip.asset, clip.source_in), (file, fps30().frame_to_tick(60)));
    // 원본이 모자라면 맞출 수 없다.
    assert_eq!(
        p.apply(EditCommand::ReplaceWithClip {
            clips: vec![second],
            item: file,
            source_in: Tick(0),
            matched: Some((fps30().frame_to_tick(10), SeqFrame(150))),
        }),
        Err(EditError::NotEnoughMedia)
    );
}

#[test]
fn through_edits_are_found_and_joined_back_into_one_clip() {
    let mut p = loaded();
    cut_in_three(&mut p);
    let seq = p.sequence().unwrap();
    // V1과 A1에 편집점이 두 개씩: 모두 통과 편집점이다.
    let edits = seq.through_edits();
    assert_eq!(edits.len(), 4);
    assert_eq!(edits.iter().filter(|e| e.at == SeqFrame(120)).count(), 2);
    let ids = ids_in(seq, "V1");
    // 가운데 클립을 고르면 그 클립이 낀 두 편집점(과 연결된 소리)을 잇고 그 위의 전환도 지운다.
    p.apply(EditCommand::JoinThroughEdits { clips: vec![ids[1]] }).unwrap();
    let seq = p.sequence().unwrap();
    assert_eq!(lane_in(seq, "V1"), [(0, 360, 1)]);
    assert_eq!(lane_in(seq, "A1"), [(0, 360, 1)]);
    assert!(seq.tracks().all(|t| t.transitions().is_empty()));
    assert!(seq.through_edits().is_empty());
    assert_eq!(p.history().last().unwrap().label, "통과 편집 결합");
    assert_eq!(
        p.apply(EditCommand::JoinThroughEdits { clips: Vec::new() }),
        Err(EditError::Unchanged)
    );
    // 원본이 이어지지 않는 편집점(가운데를 지우고 당긴 것)은 통과 편집점이 아니다.
    p.undo().unwrap();
    let seq = p.sequence().unwrap();
    let middle = ids_in(seq, "V1")[1];
    p.apply(EditCommand::RippleDelete { clips: vec![middle] }).unwrap();
    assert!(p.sequence().unwrap().through_edits().is_empty());
}

#[test]
fn default_transitions_go_on_both_ends_of_the_chosen_clips_and_their_sound() {
    let mut p = loaded();
    p.apply(EditCommand::AddEdit { at: SeqFrame(120) }).unwrap();
    let seq = p.sequence().unwrap();
    let second = ids_in(seq, "V1")[1];
    p.apply(EditCommand::ApplyDefaultTransitions { clips: vec![second] })
        .unwrap();
    let seq = p.sequence().unwrap();
    let kinds = |name: &str| -> Vec<TransitionKind> {
        let t = seq.tracks().find(|t| t.name == name).unwrap();
        t.transitions().iter().map(|x| x.kind).collect()
    };
    // 편집점 120과 끝 360에 하나씩: 영상은 교차 디졸브, 소리는 기본 오디오 전환.
    assert_eq!(kinds("V1"), [TransitionKind::CrossDissolve; 2]);
    assert_eq!(
        kinds("A1"),
        [TransitionKind::for_track(katarina_core::TrackKind::Audio); 2]
    );
    assert_eq!(p.history().last().unwrap().label, "선택 항목에 기본 전환 적용");
}

#[test]
fn a_simplified_copy_drops_disabled_clips_gaps_and_empty_tracks_and_leaves_the_original_alone() {
    use katarina_core::simplify::{Keep, Simplify};
    let mut p = loaded();
    p.apply(EditCommand::AddEdit { at: SeqFrame(120) }).unwrap();
    p.apply(EditCommand::AddEdit { at: SeqFrame(240) }).unwrap();
    let seq = p.sequence().unwrap();
    let middle = vec![ids_in(seq, "V1")[1], ids_in(seq, "A1")[1]];
    // 가운데 조각과 그 소리를 끈다.
    p.apply(EditCommand::Enable { clips: middle }).unwrap();
    let original = p.sequence().unwrap().clone();
    let tracks = |s: &Sequence| s.tracks().map(|t| t.name.clone()).collect::<Vec<_>>();
    assert!(tracks(&original).len() > 2);

    // 기본값: 비활성 클립과 빈 트랙을 지운 사본 "시퀀스 01(단순화)". 간격은 남는다.
    p.apply(EditCommand::SimplifySequence {
        options: Simplify::default(),
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "시퀀스 단순화");
    let name = format!("{}(단순화)", original.name);
    let made = sequence(&p, &name);
    assert_eq!(tracks(&made), ["V1", "A1"]);
    assert_eq!(lane_in(&made, "V1"), [(0, 120, 1), (240, 360, 1)]);
    assert_eq!(lane_in(&made, "A1"), [(0, 120, 1), (240, 360, 1)]);
    assert!(made.clips().all(|c| !original.clips().any(|o| o.id == c.id)));
    assert_eq!(p.sequence().unwrap(), &original);

    // 간격 닫기와 영상만: 소리 트랙은 빈 A1 하나만 남는다.
    p.apply(EditCommand::SimplifySequence {
        options: Simplify {
            name: "영상만".into(),
            close_gaps: true,
            keep: Keep::Video,
            ..Simplify::default()
        },
    })
    .unwrap();
    let made = sequence(&p, "영상만");
    assert_eq!(lane_in(&made, "V1"), [(0, 120, 1), (120, 240, 1)]);
    assert_eq!(tracks(&made), ["V1", "A1"]);
    assert!(lane_in(&made, "A1").is_empty());
    assert!(made.clips().all(|c| c.link.is_none()));
}

#[test]
fn a_bin_is_made_from_the_chosen_items_and_a_sequence_from_a_clip() {
    let mut p = loaded();
    let file = p.assets()[0].id;
    // 선택 항목으로 빈 만들기: 새 빈에 원본이 들어간다.
    p.apply(EditCommand::NewBinFromSelection { items: vec![file] }).unwrap();
    assert_eq!(p.history().last().unwrap().label, "선택 항목으로 빈 만들기");
    let bin = p.bins().last().unwrap().id;
    assert_eq!(p.bin_of(file), Some(bin));
    assert_eq!(
        p.apply(EditCommand::NewBinFromSelection { items: Vec::new() }),
        Err(EditError::NothingSelected)
    );

    // 클립으로 시퀀스 만들기: 이름이 원본 이름이고, 원본 전체가 0에 놓이고, 그 시퀀스를 본다.
    p.apply(EditCommand::SequenceFromClip { item: file }).unwrap();
    assert_eq!(p.history().last().unwrap().label, "클립으로 시퀀스 만들기");
    let seq = p.sequence().unwrap();
    assert_eq!(seq.name, "해변.mp4");
    assert_eq!(lane_in(seq, "V1"), [(0, 360, file.0)]);
    assert_eq!(lane_in(seq, "A1"), [(0, 360, file.0)]);
    assert_eq!(p.sequences().count(), 2);
}

#[test]
fn split_marks_place_the_sound_apart_from_the_picture_and_give_way_to_ordinary_marks() {
    let mut p = loaded();
    let asset = p.assets()[0].id;
    let rate = fps30();
    // L 컷처럼 소리가 먼저: 영상 [60, 120)은 30에, 소리 [30, 120)은 0에 삽입한다. 놓은 구간 [0, 90)만큼 민다.
    p.apply(EditCommand::PlaceSplit {
        asset,
        source_in: rate.frame_to_tick(60),
        frames: 60,
        at: SeqFrame(30),
        audio_in: rate.frame_to_tick(30),
        audio_frames: 90,
        audio_at: SeqFrame(0),
        insert: true,
    })
    .unwrap();
    let seq = p.sequence().unwrap();
    assert_eq!(lane_in(seq, "V1"), [(30, 90, asset.0), (90, 450, asset.0)]);
    assert_eq!(lane_in(seq, "A1"), [(0, 90, asset.0), (90, 450, asset.0)]);
    let first = |name: &str| seq.tracks().find(|t| t.name == name).unwrap().clips()[0].clone();
    let (v, a) = (first("V1"), first("A1"));
    assert_eq!(
        (v.source_in, a.source_in),
        (rate.frame_to_tick(60), rate.frame_to_tick(30))
    );
    assert!(v.link.is_some() && v.link == a.link);
    assert_eq!(p.playhead(), SeqFrame(90));
    assert_eq!(p.history().last().unwrap().label, "삽입");

    // 보통 시작 표시를 바꾸면 시작 분할 표시가, 끝 표시를 바꾸면 끝 분할 표시가 지워진다.
    let split = katarina_core::SplitMarks {
        video_in: Some(SeqFrame(10)),
        audio_out: Some(SeqFrame(50)),
        ..Default::default()
    };
    p.apply(EditCommand::SequenceSplit(split)).unwrap();
    assert_eq!(p.history().last().unwrap().label, "분할 표시");
    p.apply(EditCommand::SequenceMarks(Marks {
        mark_in: Some(SeqFrame(5)),
        mark_out: None,
    }))
    .unwrap();
    let left = p.sequence().unwrap().split_marks();
    assert_eq!((left.video_in, left.audio_out), (None, Some(SeqFrame(50))));

    let split = katarina_core::SplitMarks {
        audio_in: Some(Tick(7)),
        audio_out: Some(Tick(9)),
        ..Default::default()
    };
    p.apply(EditCommand::SourceSplit { asset, split }).unwrap();
    p.apply(EditCommand::SourceMarks {
        asset,
        marks: Marks {
            mark_in: None,
            mark_out: Some(Tick(20)),
        },
    })
    .unwrap();
    assert_eq!(p.source_split(asset).audio_out, None);
    assert_eq!(p.source_split(asset).audio_in, Some(Tick(7)));
}

#[test]
fn automate_to_sequence_lays_items_end_to_end_with_overlaps_or_on_unnumbered_markers() {
    let mut p = loaded();
    let beach = p.assets()[0].id;
    let seq = new_sequence(&mut p, "자동");
    // 해변의 표시 구간 [30, 90)(60프레임)과 해변 전체(360프레임)를 차례로 삽입: 겹침 30이 두 번째 클립을
    // 30프레임 당기고, 그 컷에 영상·소리 전환이 30프레임으로 걸린다.
    p.apply(EditCommand::SourceMarks {
        asset: beach,
        marks: Marks {
            mark_in: Some(fps30().frame_to_tick(30)),
            mark_out: Some(fps30().frame_to_tick(89)),
        },
    })
    .unwrap();
    p.apply(EditCommand::AutomateToSequence {
        items: vec![beach, seq, beach],
        at: SeqFrame(0),
        still_frames: None,
        options: katarina_core::Automate::default(),
    })
    .unwrap();
    let s = p.sequence().unwrap();
    assert_eq!(lane_in(s, "V1"), [(0, 30, beach.0), (30, 90, beach.0)]);
    assert_eq!(lane_in(s, "A1"), [(0, 30, beach.0), (30, 90, beach.0)]);
    for name in ["V1", "A1"] {
        let t = s.tracks().find(|t| t.name == name).unwrap();
        assert_eq!(
            t.transitions().iter().map(|x| x.frames).collect::<Vec<_>>(),
            [30],
            "{name}"
        );
    }
    assert_eq!(p.selection().len(), 4);
    assert_eq!(p.history().last().unwrap().label, "시퀀스로 자동화");

    // 번호 없는 마커에 덮어쓰기: 마커가 하나뿐이면 첫 항목만 그 자리에 놓인다.
    p.undo().unwrap();
    p.apply(EditCommand::AddMarker { at: SeqFrame(100) }).unwrap();
    let options = katarina_core::Automate {
        at_markers: true,
        insert: false,
        ..Default::default()
    };
    p.apply(EditCommand::AutomateToSequence {
        items: vec![beach, beach],
        at: SeqFrame(0),
        still_frames: None,
        options: options.clone(),
    })
    .unwrap();
    assert_eq!(lane_in(p.sequence().unwrap(), "V1"), [(100, 160, beach.0)]);
    p.undo().unwrap();
    p.undo().unwrap();
    assert_eq!(
        p.apply(EditCommand::AutomateToSequence {
            items: vec![beach],
            at: SeqFrame(0),
            still_frames: None,
            options,
        }),
        Err(EditError::NoUnnumberedMarkers)
    );
}

#[test]
fn modify_timecode_sets_the_items_start_and_tape_name_and_can_go_back_to_the_files() {
    let mut p = loaded();
    let asset = p.assets()[0].id;
    let modify = |p: &mut Project, timecode: Option<&str>, tape: &str| {
        p.apply(EditCommand::ModifyTimecode {
            asset,
            timecode: timecode.map(str::to_string),
            tape_name: tape.to_string(),
        })
    };
    assert_eq!(p.assets()[0].start_timecode(), None);
    modify(&mut p, Some(" 01:00:00;02 "), " A001 ").unwrap();
    assert_eq!(p.history().last().unwrap().label, "클립 수정: 타임코드");
    let a = &p.assets()[0];
    assert_eq!(
        (a.start_timecode(), a.tape_name.as_deref()),
        (Some("01:00:00;02"), Some("A001"))
    );
    assert_eq!(modify(&mut p, Some("01:00:00;02"), "A001"), Err(EditError::Unchanged));
    assert_eq!(modify(&mut p, Some("1:00"), ""), Err(EditError::BadTimecode));
    assert_eq!(modify(&mut p, Some("25:00:00:00"), ""), Err(EditError::BadTimecode));
    // 저장했다 열어도 남고, 파일 정보는 그대로다.
    let opened = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(opened.assets()[0].start_timecode(), Some("01:00:00;02"));
    assert_eq!(opened.assets()[0].info.timecode, None);
    // 파일 타임코드 사용: 정한 값을 지우고, 빈 테이프 이름도 지운다.
    modify(&mut p, None, "").unwrap();
    let a = &p.assets()[0];
    assert_eq!((a.timecode.as_deref(), a.tape_name.as_deref()), (None, None));
    p.undo().unwrap();
    assert_eq!(p.assets()[0].start_timecode(), Some("01:00:00;02"));
    // 시퀀스는 원본 항목이 아니다.
    let seq = p.active_sequence().unwrap();
    assert_eq!(
        p.apply(EditCommand::ModifyTimecode {
            asset: seq,
            timecode: Some("00:00:10:00".into()),
            tape_name: String::new(),
        }),
        Err(EditError::UnknownAsset(seq))
    );
}

#[test]
fn interpret_footage_sets_the_items_colour_space_and_plans_read_it_until_undone() {
    let mut p = loaded();
    let asset = p.assets()[0].id;
    let seq = p.active_sequence().unwrap();
    let interpret = |p: &mut Project, color_space: Option<ColorSpace>| {
        p.apply(EditCommand::InterpretFootage {
            items: vec![asset],
            color_space,
        })
    };
    let hdr = |p: &Project| {
        p.render_plan()
            .unwrap()
            .asset(asset)
            .unwrap()
            .info
            .video
            .as_ref()
            .unwrap()
            .hdr
    };
    assert_eq!(hdr(&p), None);
    // 파일 정보는 그대로고, 그리는 계획이 해석을 읽는다.
    interpret(&mut p, Some(ColorSpace::SLog3SGamut3Cine)).unwrap();
    assert_eq!(p.history().last().unwrap().label, "푸티지 해석");
    assert_eq!(p.assets()[0].color_space, Some(ColorSpace::SLog3SGamut3Cine));
    assert_eq!(p.assets()[0].info.video.as_ref().unwrap().hdr, None);
    assert_eq!(hdr(&p), Some(Hdr::Space(ColorSpace::SLog3SGamut3Cine)));
    assert_eq!(
        interpret(&mut p, Some(ColorSpace::SLog3SGamut3Cine)),
        Err(EditError::Unchanged)
    );
    // HLG·PQ는 HDR 변환, Rec. 709는 SDR 그대로다.
    interpret(&mut p, Some(ColorSpace::Rec2100Hlg)).unwrap();
    assert_eq!(hdr(&p), Some(Hdr::Hlg));
    interpret(&mut p, Some(ColorSpace::Rec2100Pq)).unwrap();
    assert_eq!(hdr(&p), Some(Hdr::Pq { peak_nits: 1000 }));
    // 저장했다 열어도 남는다.
    let opened = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(opened.assets()[0].color_space, Some(ColorSpace::Rec2100Pq));
    // 파일 메타데이터 사용으로 되돌리고, 실행 취소는 앞의 해석을 돌려준다.
    interpret(&mut p, None).unwrap();
    assert_eq!((p.assets()[0].color_space, hdr(&p)), (None, None));
    p.undo().unwrap();
    assert_eq!(hdr(&p), Some(Hdr::Pq { peak_nits: 1000 }));
    // 시퀀스는 원본 항목이 아니다.
    assert_eq!(
        p.apply(EditCommand::InterpretFootage {
            items: vec![seq],
            color_space: Some(ColorSpace::Rec709),
        }),
        Err(EditError::UnknownAsset(seq))
    );
    // 파일의 HDR을 SDR로 읽게 할 수도 있다.
    let mut info = p.assets()[0].info.clone();
    info.video.as_mut().unwrap().hdr = Some(Hdr::Hlg);
    let hlg = katarina_core::MediaAsset {
        info,
        color_space: Some(ColorSpace::Rec709),
        ..p.assets()[0].clone()
    };
    assert_eq!(hlg.interpreted().info.video.unwrap().hdr, None);
    assert_eq!(
        ColorSpace::of_file(hlg.info.video.as_ref().unwrap()),
        ColorSpace::Rec2100Hlg
    );
}

#[test]
fn subclips_are_ranges_of_their_file_that_limit_trims_and_convert_back_to_master_clips() {
    let mut p = loaded();
    let file = p.assets()[0].id;
    let bin = new_bin(&mut p);
    move_to(&mut p, &[file], Some(bin)).unwrap();
    p.apply(EditCommand::SetLabel {
        items: vec![file],
        clips: Vec::new(),
        label: katarina_core::Label::Mango,
    })
    .unwrap();
    let f = |n: i64| fps30().frame_to_tick(n);
    // 구간 밖(10)과 안(150) 마커.
    for at in [10, 150] {
        p.apply(EditCommand::AddSourceMarker { asset: file, at: f(at) })
            .unwrap();
    }
    let sub = |start: i64, end: i64, restrict_trims: bool| Subclip {
        start: f(start),
        end: f(end),
        restrict_trims,
    };
    let make = |p: &mut Project, item: AssetId, s: Subclip| {
        p.apply(EditCommand::MakeSubclip {
            item,
            name: String::new(),
            subclip: s,
        })
    };
    // 거꾸로 된 구간과 파일 밖은 안 된다.
    assert_eq!(make(&mut p, file, sub(100, 100, true)), Err(EditError::EmptyRange));
    assert_eq!(
        make(&mut p, file, sub(100, 361, true)),
        Err(EditError::SourceRange(file))
    );
    make(&mut p, file, sub(100, 200, true)).unwrap();
    assert_eq!(p.history().last().unwrap().label, "하위 클립 만들기");
    let made = p.assets().last().unwrap().clone();
    assert_eq!(made.name(), "해변.mp4.Subclip");
    assert_eq!(made.subclip, Some(sub(100, 200, true)));
    assert_eq!(made.info, p.assets()[0].info);
    // 원래 항목의 빈과 레이블, 구간 안의 마커(하위 클립의 시작부터 센다)를 물려받는다.
    assert_eq!(p.bin_of(made.id), Some(bin));
    assert_eq!(p.item_label(made.id), katarina_core::Label::Mango);
    let markers = p.markers_of(MarkerOwner::Source(made.id)).unwrap();
    assert_eq!(markers.iter().map(|m| m.at).collect::<Vec<_>>(), vec![f(50)]);
    // 소스 모니터에는 그 구간만 보인다.
    let plan = katarina_core::RenderPlan::source(&made, fps30());
    assert_eq!(plan.total_frames, 100);
    assert_eq!((plan.segments[0].src_in.0, plan.segments[0].src_out.0), (100, 200));
    // 중복 항목 통합은 하위 클립을 원래 항목과 합치지 않는다.
    assert_eq!(p.apply(EditCommand::ConsolidateDuplicates), Err(EditError::Unchanged));

    // 하위 클립의 클립은 파일 시각을 그대로 쓰고, 트림은 구간 밖으로 늘지 않는다.
    p.apply(EditCommand::Insert {
        asset: made.id,
        source_in: f(100),
        frames: 100,
        at: SeqFrame(0),
    })
    .unwrap();
    let clip = p.sequence().unwrap().video_tracks()[0].clips()[0].id;
    let trim = |p: &mut Project, edge: Edge, delta: i64| {
        p.apply(EditCommand::Trim {
            clip,
            edge,
            delta,
            ripple: true,
            linked: true,
        })
    };
    assert_eq!(trim(&mut p, Edge::Out, 1), Err(EditError::OutOfSource(clip)));
    assert_eq!(trim(&mut p, Edge::In, -1), Err(EditError::OutOfSource(clip)));
    trim(&mut p, Edge::Out, -10).unwrap();
    // 제한을 끄면 파일 끝까지 늘일 수 있다. 구간을 바꾸면 마커가 새 시작에 맞춰 옮겨지고 밖의 것은 빠진다.
    p.apply(EditCommand::EditSubclip {
        item: made.id,
        subclip: Some(sub(120, 200, false)),
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "하위 클립 편집");
    trim(&mut p, Edge::Out, 30).unwrap();
    let markers = p.markers_of(MarkerOwner::Source(made.id)).unwrap();
    assert_eq!(markers.iter().map(|m| m.at).collect::<Vec<_>>(), vec![f(30)]);
    assert_eq!(
        p.apply(EditCommand::EditSubclip {
            item: made.id,
            subclip: Some(sub(120, 200, false)),
        }),
        Err(EditError::Unchanged)
    );
    // 원래 항목은 하위 클립이 아니다.
    assert_eq!(
        p.apply(EditCommand::EditSubclip {
            item: file,
            subclip: None
        }),
        Err(EditError::BadSubclip)
    );
    // 마스터 클립으로 바꾸면 파일 전체가 보이고, 구간은 표시가 되고, 마커는 파일 시각이 된다.
    p.apply(EditCommand::EditSubclip {
        item: made.id,
        subclip: None,
    })
    .unwrap();
    let master = p.asset(made.id).unwrap();
    assert_eq!(master.subclip, None);
    assert_eq!(
        p.source_marks(made.id),
        Marks {
            mark_in: Some(f(120)),
            mark_out: Some(f(199)),
        }
    );
    let markers = p.markers_of(MarkerOwner::Source(made.id)).unwrap();
    assert_eq!(markers.iter().map(|m| m.at).collect::<Vec<_>>(), vec![f(150)]);
    // 저장했다 열어도, 되돌려도 하위 클립이 돌아온다.
    p.undo().unwrap();
    let opened = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(opened.asset(made.id).unwrap().subclip, Some(sub(120, 200, false)));
    // 하위 클립의 하위 클립도 같은 파일의 구간이다. 사진·시퀀스는 하위 클립이 될 수 없다.
    make(&mut p, made.id, sub(130, 140, true)).unwrap();
    assert_eq!(p.assets().last().unwrap().subclip, Some(sub(130, 140, true)));
    let seq = p.active_sequence().unwrap();
    assert_eq!(make(&mut p, seq, sub(0, 10, true)), Err(EditError::UnknownAsset(seq)));
}

#[test]
fn scene_edit_detection_cuts_marks_and_makes_a_bin_of_subclips_in_one_step() {
    let mut p = loaded();
    let file = p.assets()[0].id;
    let f = |n: i64| fps30().frame_to_tick(n);
    // 머리를 30프레임 리플로 다듬어 클립이 시퀀스 0에서 원본 30부터 보인다.
    let v1 = ids_in(p.sequence().unwrap(), "V1")[0];
    p.apply(EditCommand::Trim {
        clip: v1,
        edge: Edge::In,
        delta: 30,
        ripple: true,
        linked: true,
    })
    .unwrap();
    assert_eq!(lane_in(p.sequence().unwrap(), "V1"), [(0, 330, file.0)]);
    let detect = |cuts, subclips, markers| EditCommand::SceneEditDetection {
        scenes: vec![(v1, vec![SeqFrame(60), SeqFrame(150)])],
        cuts,
        subclips,
        markers,
    };
    // 할 일이 없으면 바꿀 것이 없다.
    assert_eq!(p.apply(detect(false, false, false)), Err(EditError::Unchanged));
    let (items, bins) = (p.assets().len(), p.bins().len());
    p.apply(detect(true, true, true)).unwrap();
    assert_eq!(p.history().last().unwrap().label, "장면 편집 감지");
    // 컷: 클립과 연결된 소리가 60·150에서 나뉜다.
    let seq = p.sequence().unwrap();
    assert_eq!(
        lane_in(seq, "V1"),
        [(0, 60, file.0), (60, 150, file.0), (150, 330, file.0)]
    );
    assert_eq!(lane_in(seq, "A1"), lane_in(seq, "V1"));
    assert_eq!(ids_in(seq, "V1")[0], v1);
    // 마커: 원본의 컷 시각(원본 90·180)에 "장면 편집".
    let markers = p.markers_of(MarkerOwner::Source(file)).unwrap();
    let at: Vec<(Tick, &str)> = markers.iter().map(|m| (m.at, m.name.as_str())).collect();
    assert_eq!(at, [(f(90), "장면 편집"), (f(180), "장면 편집")]);
    // 하위 클립: 맨 위의 새 빈 "해변.mp4 장면"에 장면마다(원본 30–90, 90–180, 180–360).
    assert_eq!(p.bins().len(), bins + 1);
    let bin = p.bins().last().unwrap();
    assert_eq!(bin.name, "해변.mp4 장면");
    assert_eq!(p.bin_of(bin.id), None);
    let made: Vec<_> = p.assets()[items..]
        .iter()
        .map(|a| (a.name(), a.subclip.map(|s| (s.start, s.end)), p.bin_of(a.id)))
        .collect();
    assert_eq!(
        made,
        [
            ("해변.mp4 장면 01".to_string(), Some((f(30), f(90))), Some(bin.id)),
            ("해변.mp4 장면 02".to_string(), Some((f(90), f(180))), Some(bin.id)),
            ("해변.mp4 장면 03".to_string(), Some((f(180), f(360))), Some(bin.id)),
        ]
    );
    // 한 번에 되돌린다.
    p.undo();
    assert_eq!(lane_in(p.sequence().unwrap(), "V1"), [(0, 330, file.0)]);
    assert_eq!((p.assets().len(), p.bins().len()), (items, bins));
    assert!(p.markers_of(MarkerOwner::Source(file)).unwrap_or_default().is_empty());
}
