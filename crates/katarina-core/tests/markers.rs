//! 마커: 모델, 편집 명령, 소스 마커, 시퀀스 마커 리플, 복사/붙여넣기. FilmCraft의 마커 테스트
//! (`engine/tests/marker_properties.rs`, `engine/src/sequence_tools_tests.rs`, `engine/src/source_monitor.rs`,
//! `project/src/marker_color.rs`)를 옮겼다.

use std::path::PathBuf;

use katarina_core::{
    AudioStreamInfo, ClipId, Edge, EditCommand, EditError, FrameRate, HexColor, Label, Marker, MarkerChange,
    MarkerColor, MarkerId, MarkerKind, MarkerOwner, MediaInfo, MediaKind, Project, SeqFrame, Tick, TrackChange,
    VideoStreamInfo,
};

fn fps30() -> FrameRate {
    FrameRate::new(30, 1).unwrap()
}

fn media(name: &str, frames: i64) -> MediaInfo {
    MediaInfo {
        path: PathBuf::from(format!("/videos/{name}.mp4")),
        kind: MediaKind::Movie,
        frame_rate: fps30(),
        frame_count: frames,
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

/// 12초(360프레임) 영상 하나를 가져와 V1·A1에 놓은 프로젝트.
fn loaded() -> Project {
    let mut p = Project::new();
    p.apply(EditCommand::Import(media("해변", 360))).unwrap();
    p
}

fn sequence_owner(p: &Project) -> MarkerOwner {
    MarkerOwner::Sequence(p.active_sequence().unwrap())
}

/// 마커를 더하고 그 번호를 돌려준다(가장 최근에 번호를 받은 마커).
fn add(p: &mut Project, at: i64) -> MarkerId {
    p.apply(EditCommand::AddMarker { at: SeqFrame(at) }).unwrap();
    newest(p)
}

fn newest(p: &Project) -> MarkerId {
    p.sequence().unwrap().markers().iter().map(|m| m.id).max().unwrap()
}

fn marker(p: &Project, id: MarkerId) -> Marker {
    p.sequence().unwrap().marker(id).unwrap().clone()
}

fn starts(p: &Project) -> Vec<i64> {
    p.sequence().unwrap().markers().iter().map(|m| m.at.0).collect()
}

fn edit(p: &mut Project, ids: &[MarkerId], change: MarkerChange) -> Result<(), EditError> {
    let owner = sequence_owner(p);
    p.apply(EditCommand::EditMarkers {
        owner,
        ids: ids.to_vec(),
        change: Box::new(change),
    })
}

fn clips(p: &Project, track: &str) -> Vec<ClipId> {
    let seq = p.sequence().unwrap();
    let t = seq.tracks().find(|t| t.name == track).unwrap();
    t.clips().iter().map(|c| c.id).collect()
}

#[test]
fn old_projects_load_their_markers_with_fresh_distinct_ids() {
    let mut p = loaded();
    p.apply(EditCommand::AddMarker { at: SeqFrame(30) }).unwrap();
    // 마커에 번호가 없던 옛 파일: {"at":30,"name":""}.
    let mut file: serde_json::Value = serde_json::from_str(&p.to_json()).unwrap();
    file["document"]["sequences"][0]["markers"] = serde_json::json!([{"at": 90, "name": ""}, {"at": 30, "name": "b"}]);
    let old = Project::from_json(&file.to_string()).unwrap();
    let markers = old.sequence().unwrap().markers();
    assert_eq!(starts(&old), [30, 90], "kept in time order");
    assert_eq!(markers[0].name, "b");
    assert!(
        markers
            .iter()
            .all(|m| m.kind == MarkerKind::Comment && m.color == Label::Green && m.len == 0)
    );
    let (a, b) = (markers[0].id, markers[1].id);
    assert!(a != MarkerId(0) && b != MarkerId(0) && a != b, "{a:?} {b:?}");
    // 다른 번호(트랙, 클립)와 겹치지 않는다.
    let seq = old.sequence().unwrap();
    let used: Vec<u64> = seq
        .tracks()
        .map(|t| t.id.0)
        .chain(seq.clips().map(|c| c.id.0))
        .collect();
    assert!(!used.contains(&a.0) && !used.contains(&b.0));
    // 저장했다 열어도 같은 번호이고, 새 마커는 새 번호를 받는다.
    let mut again = Project::from_json(&old.to_json()).unwrap();
    assert_eq!(again.sequence().unwrap().markers(), old.sequence().unwrap().markers());
    let fresh = add(&mut again, 10);
    assert!(fresh != a && fresh != b);

    // 번호가 겹치는 마커(손으로 고친 파일)는 따로 고칠 수 있게 새 번호를 받는다.
    file["document"]["sequences"][0]["markers"] = serde_json::json!([{"id": 7, "at": 10}, {"id": 7, "at": 20}]);
    let twins = Project::from_json(&file.to_string()).unwrap();
    let ids: Vec<MarkerId> = twins.sequence().unwrap().markers().iter().map(|m| m.id).collect();
    assert_eq!(ids[0], MarkerId(7));
    assert!(ids[1] != MarkerId(7) && ids[1] != MarkerId(0), "{ids:?}");
    // 음수 시간·길이, 넘치는 끝, 너무 긴 범위는 망가진 파일이다.
    for bad in [
        serde_json::json!({"at": -1}),
        serde_json::json!({"at": 10, "len": -5}),
        serde_json::json!({"at": i64::MAX, "len": 1}),
        serde_json::json!({"at": 0, "len": 10_000_001}),
    ] {
        file["document"]["sequences"][0]["markers"] = serde_json::json!([bad]);
        assert!(
            matches!(
                Project::from_json(&file.to_string()),
                Err(katarina_core::ProjectFileError::Damaged(_))
            ),
            "{bad}"
        );
    }
}

#[test]
fn range_chapter_and_flash_cue_markers() {
    let mut p = loaded();
    p.apply(EditCommand::AddRangeMarker {
        at: SeqFrame(24),
        len: 30,
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "범위 마커 추가");
    let m = marker(&p, newest(&p));
    assert_eq!((m.at, m.len, m.kind), (SeqFrame(24), 30, MarkerKind::Comment));
    // 길이는 0보다 크고 1000만 프레임 이하다.
    let before = p.to_json();
    for len in [0, -1, 10_000_001] {
        assert_eq!(
            p.apply(EditCommand::AddRangeMarker { at: SeqFrame(10), len }),
            Err(EditError::BadMarker)
        );
        assert_eq!(p.to_json(), before);
    }
    p.apply(EditCommand::AddChapterMarker { at: SeqFrame(100) }).unwrap();
    assert_eq!(p.history().last().unwrap().label, "챕터 마커 추가");
    let m = marker(&p, newest(&p));
    assert_eq!(
        (m.kind, m.name.as_str(), m.at),
        (MarkerKind::Chapter, "챕터 1", SeqFrame(100))
    );
    p.apply(EditCommand::AddChapterMarker { at: SeqFrame(50) }).unwrap();
    assert_eq!(marker(&p, newest(&p)).name, "챕터 2");
    // 플래시 큐: 이름이 비면 "큐 포인트 n".
    p.apply(EditCommand::AddFlashCueMarker {
        at: SeqFrame(60),
        name: String::new(),
        comment: "설명".into(),
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "플래시 큐 마커 추가");
    let m = marker(&p, newest(&p));
    assert_eq!(
        (m.kind, m.name.as_str(), m.comment.as_str()),
        (MarkerKind::FlashCue, "큐 포인트 1", "설명")
    );
    p.apply(EditCommand::AddFlashCueMarker {
        at: SeqFrame(70),
        name: "시작".into(),
        comment: String::new(),
    })
    .unwrap();
    assert_eq!(marker(&p, newest(&p)).name, "시작");
    assert_eq!(starts(&p), [24, 50, 60, 70, 100]);
    p.apply(EditCommand::ClearMarkers).unwrap();
    assert!(starts(&p).is_empty());
}

#[test]
fn marker_kinds_edit_atomically_in_one_undo_step() {
    let mut p = loaded();
    let id = add(&mut p, 0);
    for kind in [
        MarkerKind::Chapter,
        MarkerKind::Segmentation,
        MarkerKind::WebLink,
        MarkerKind::FlashCue,
        MarkerKind::Comment,
    ] {
        let before = p.to_json();
        let steps = p.history().len();
        edit(
            &mut p,
            &[id],
            MarkerChange {
                kind: Some(kind),
                name: Some("바뀜".into()),
                comment: Some("함께".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(marker(&p, id).kind, kind);
        assert_eq!(p.history().len(), steps + 1);
        assert_eq!(p.history().last().unwrap().label, "마커 편집");
        p.undo();
        assert_eq!(p.to_json(), before);
        p.redo();
        assert_eq!(marker(&p, id).kind, kind);
    }
}

#[test]
fn edit_marker_sets_every_field_in_one_undo_step_and_rejects_hostile_values() {
    let mut p = loaded();
    let id = add(&mut p, 10);
    let before = p.to_json();
    let steps = p.history().len();
    let hostile = [
        (
            vec![id],
            MarkerChange {
                len: Some(-1),
                ..Default::default()
            },
        ),
        (
            vec![id],
            MarkerChange {
                len: Some(10_000_001),
                ..Default::default()
            },
        ),
        (
            vec![id],
            MarkerChange {
                len: Some(i64::MAX),
                ..Default::default()
            },
        ),
        (
            vec![id],
            MarkerChange {
                at: Some(-1),
                ..Default::default()
            },
        ),
        (
            vec![id],
            MarkerChange {
                at: Some(i64::MAX),
                len: Some(1),
                ..Default::default()
            },
        ),
        (
            vec![MarkerId(id.0 + 1000)],
            MarkerChange {
                name: Some("x".into()),
                ..Default::default()
            },
        ),
        (
            vec![],
            MarkerChange {
                name: Some("x".into()),
                ..Default::default()
            },
        ),
        (
            vec![id],
            MarkerChange {
                author: Some("a\nb".into()),
                ..Default::default()
            },
        ),
        (
            vec![id],
            MarkerChange {
                author: Some("a".repeat(1025)),
                ..Default::default()
            },
        ),
        (
            vec![id],
            MarkerChange {
                name: Some("a".repeat(65_537)),
                ..Default::default()
            },
        ),
        (
            vec![id],
            MarkerChange {
                comment: Some("a".repeat(65_537)),
                ..Default::default()
            },
        ),
        (
            vec![id],
            MarkerChange {
                url: Some("javascript:alert(1)".into()),
                ..Default::default()
            },
        ),
        (
            vec![id],
            MarkerChange {
                url: Some("https://user:pw@example.com".into()),
                ..Default::default()
            },
        ),
    ];
    for (ids, change) in hostile {
        assert!(
            edit(&mut p, &ids, change.clone()).is_err(),
            "{change:?} must be rejected"
        );
        assert_eq!(p.to_json(), before, "{change:?} must leave the project unchanged");
        assert_eq!(p.history().len(), steps);
    }
    edit(
        &mut p,
        &[id],
        MarkerChange {
            name: Some("인트로".into()),
            comment: Some("줄이기".into()),
            author: Some("편집자".into()),
            url: Some(" https://example.com/review ".into()),
            kind: Some(MarkerKind::WebLink),
            color: Some(MarkerColor::Preset(Label::Blue)),
            at: None,
            len: Some(48),
        },
    )
    .unwrap();
    let m = marker(&p, id);
    assert_eq!(
        (
            m.name.as_str(),
            m.comment.as_str(),
            m.author.as_str(),
            m.color,
            m.kind,
            m.len
        ),
        ("인트로", "줄이기", "편집자", Label::Blue, MarkerKind::WebLink, 48)
    );
    assert_eq!(m.url, "https://example.com/review", "trimmed");
    p.undo();
    assert_eq!(p.to_json(), before, "one undo restores the marker");
}

#[test]
fn custom_colours_and_authors_survive_undo_and_reopen() {
    let mut p = loaded();
    let id = add(&mut p, 0);
    let pink = HexColor::parse("#ff80c0").unwrap();
    edit(
        &mut p,
        &[id],
        MarkerChange {
            color: Some(MarkerColor::Custom(pink)),
            author: Some("BENJI".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let original = marker(&p, id);
    assert_eq!(original.rgb(), [255, 128, 192]);
    assert_eq!(original.color_name(), "#FF80C0");
    let reopened = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(reopened.sequence().unwrap().marker(id), Some(&original));
    // 다른 값만 바꾸면 사용자 지정 색은 그대로다.
    edit(
        &mut p,
        &[id],
        MarkerChange {
            comment: Some("유지".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(marker(&p, id).custom_color, Some(pink));
    // 기본 색을 고르면 사용자 지정 색이 지워진다. 빈 작성자는 지운다.
    edit(
        &mut p,
        &[id],
        MarkerChange {
            color: Some(MarkerColor::Preset(Label::Blue)),
            author: Some(String::new()),
            ..Default::default()
        },
    )
    .unwrap();
    let m = marker(&p, id);
    assert_eq!((m.color, m.custom_color, m.author.as_str()), (Label::Blue, None, ""));
    p.undo();
    assert_eq!(marker(&p, id).custom_color, Some(pink));
    assert_eq!(marker(&p, id).author, "BENJI");
}

#[test]
fn marker_time_edits_are_sorted_and_reject_more_than_one_marker() {
    let mut p = loaded();
    let first = add(&mut p, 10);
    let second = add(&mut p, 20);
    edit(
        &mut p,
        &[first],
        MarkerChange {
            at: Some(30),
            len: Some(5),
            ..Default::default()
        },
    )
    .unwrap();
    let markers = p.sequence().unwrap().markers();
    assert_eq!(markers[0].id, second);
    assert_eq!((markers[1].at, markers[1].len), (SeqFrame(30), 5));
    // 시간과 길이는 마커 하나만 바꾼다.
    let before = p.to_json();
    assert_eq!(
        edit(
            &mut p,
            &[first, second],
            MarkerChange {
                at: Some(40),
                ..Default::default()
            }
        ),
        Err(EditError::BadMarker)
    );
    assert_eq!(p.to_json(), before);
    edit(
        &mut p,
        &[first],
        MarkerChange {
            len: Some(0),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(marker(&p, first).len, 0);
}

#[test]
fn bulk_marker_changes_are_owner_scoped_atomic_and_one_undo() {
    let mut p = loaded();
    let owner = sequence_owner(&p);
    let a = add(&mut p, 10);
    let b = add(&mut p, 10);
    // 다른 시퀀스를 열어도 주인을 밝힌 편집은 처음 시퀀스의 마커를 고친다.
    p.apply(EditCommand::NewSequence {
        name: String::new(),
        width: 1920,
        height: 1080,
        frame_rate: fps30(),
        sample_rate: 48_000,
    })
    .unwrap();
    assert_ne!(sequence_owner(&p), owner);
    let before = p.to_json();
    let steps = p.history().len();
    let grey = HexColor::parse("#123456").unwrap();
    p.apply(EditCommand::EditMarkers {
        owner,
        ids: vec![a, b],
        change: Box::new(MarkerChange {
            color: Some(MarkerColor::Custom(grey)),
            ..Default::default()
        }),
    })
    .unwrap();
    assert_eq!(p.history().len(), steps + 1);
    let MarkerOwner::Sequence(first) = owner else {
        unreachable!()
    };
    assert!(
        p.sequence_by_id(first)
            .unwrap()
            .markers()
            .iter()
            .all(|m| m.rgb() == [0x12, 0x34, 0x56])
    );
    p.undo();
    assert_eq!(p.to_json(), before);
    // 없는 마커가 하나라도 있으면 아무것도 바뀌지 않는다.
    for ids in [vec![a, MarkerId(u64::MAX)], vec![]] {
        let change = Box::new(MarkerChange {
            name: Some("x".into()),
            ..Default::default()
        });
        for command in [
            EditCommand::EditMarkers {
                owner,
                ids: ids.clone(),
                change: change.clone(),
            },
            EditCommand::DeleteMarkers {
                owner,
                ids: ids.clone(),
            },
        ] {
            assert!(p.apply(command).is_err());
            assert_eq!(p.to_json(), before);
        }
    }
    p.apply(EditCommand::DeleteMarkers { owner, ids: vec![a] }).unwrap();
    assert_eq!(p.history().last().unwrap().label, "마커 삭제");
    let left: Vec<MarkerId> = p
        .sequence_by_id(first)
        .unwrap()
        .markers()
        .iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(left, [b]);
    p.undo();
    p.apply(EditCommand::DeleteMarkers { owner, ids: vec![a, b] }).unwrap();
    assert!(p.sequence_by_id(first).unwrap().markers().is_empty());
    p.undo();
    assert_eq!(p.to_json(), before);
}

#[test]
fn source_markers_keep_their_owner_enforce_bounds_and_stay_apart_from_sequence_markers() {
    let mut p = loaded();
    p.apply(EditCommand::Import(media("숲", 90))).unwrap();
    let source = p.assets()[1].id;
    let owner = MarkerOwner::Source(source);
    let frame = |n: i64| fps30().frame_to_tick(n);
    p.apply(EditCommand::AddSourceMarker {
        asset: source,
        at: frame(0),
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "소스 마커 추가");
    assert!(p.sequence().unwrap().markers().is_empty(), "sequence markers are apart");
    let markers = p.markers_of(owner).unwrap();
    assert_eq!(markers.len(), 1);
    let id = markers[0].id;
    // 원본 밖에는 놓을 수 없다(90프레임 = 3초).
    for at in [Tick(-1), frame(90)] {
        assert_eq!(
            p.apply(EditCommand::AddSourceMarker { asset: source, at }),
            Err(EditError::BadMarker)
        );
    }
    p.apply(EditCommand::EditMarkers {
        owner,
        ids: vec![id],
        change: Box::new(MarkerChange {
            at: Some(frame(1).0),
            len: Some(frame(2).0),
            kind: Some(MarkerKind::WebLink),
            url: Some("https://example.com/source".into()),
            ..Default::default()
        }),
    })
    .unwrap();
    let m = &p.markers_of(owner).unwrap()[0];
    assert_eq!((m.at, m.len, m.kind), (frame(1), frame(2).0, MarkerKind::WebLink));
    assert_eq!(m.url, "https://example.com/source");
    let before = p.to_json();
    for (at, len) in [
        (Some(frame(90).0), None),
        (Some(frame(89).0), Some(frame(2).0)),
        (None, Some(i64::MAX)),
        (Some(-1), None),
    ] {
        let change = Box::new(MarkerChange {
            at,
            len,
            ..Default::default()
        });
        assert!(
            p.apply(EditCommand::EditMarkers {
                owner,
                ids: vec![id],
                change
            })
            .is_err()
        );
        assert_eq!(p.to_json(), before);
    }
    // 시퀀스 마커 명령은 소스 마커를 건드리지 않고, 반대도 같다.
    p.apply(EditCommand::AddMarker { at: SeqFrame(1) }).unwrap();
    p.apply(EditCommand::ClearMarkers).unwrap();
    assert_eq!(p.markers_of(owner).unwrap().len(), 1);
    p.apply(EditCommand::AddMarker { at: SeqFrame(1) }).unwrap();
    p.apply(EditCommand::ClearSourceMarkers {
        asset: source,
        at: None,
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "소스 마커 지우기");
    assert!(p.markers_of(owner).unwrap().is_empty());
    assert_eq!(starts(&p), [1]);
    assert_eq!(
        p.apply(EditCommand::ClearSourceMarkers {
            asset: source,
            at: None
        }),
        Err(EditError::NoMarker)
    );
    // 저장했다 열어도 소스 마커가 남는다.
    p.undo();
    let reopened = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(reopened.markers_of(owner), p.markers_of(owner));
    // 재생 헤드의 소스 마커만 지운다.
    p.apply(EditCommand::AddSourceMarker {
        asset: source,
        at: frame(5),
    })
    .unwrap();
    p.apply(EditCommand::ClearSourceMarkers {
        asset: source,
        at: Some(frame(5)),
    })
    .unwrap();
    assert_eq!(p.markers_of(owner).unwrap().len(), 1);
}

#[test]
fn a_sequence_in_the_source_monitor_uses_its_sequence_markers() {
    let mut p = loaded();
    let seq = p.active_sequence().unwrap();
    let owner = MarkerOwner::Source(seq);
    p.apply(EditCommand::AddSourceMarker {
        asset: seq,
        at: fps30().frame_to_tick(45),
    })
    .unwrap();
    assert_eq!(starts(&p), [45]);
    let id = newest(&p);
    // 소스 쪽 편집의 시간은 틱이다.
    p.apply(EditCommand::EditMarkers {
        owner,
        ids: vec![id],
        change: Box::new(MarkerChange {
            at: Some(fps30().frame_to_tick(60).0),
            len: Some(fps30().frame_to_tick(30).0),
            ..Default::default()
        }),
    })
    .unwrap();
    assert_eq!((marker(&p, id).at, marker(&p, id).len), (SeqFrame(60), 30));
    let shown = p.markers_of(owner).unwrap();
    assert_eq!(
        (shown[0].at, shown[0].len),
        (fps30().frame_to_tick(60), fps30().frame_to_tick(30).0)
    );
    assert_eq!(p.markers_of(sequence_owner(&p)), Some(shown));
}

#[test]
fn ripple_sequence_markers_follow_ripple_edits() {
    let mut p = loaded();
    let source = p.assets()[0].id;
    add(&mut p, 30);
    add(&mut p, 200);
    // 꺼져 있으면 구간 삭제(간격 닫기)도 마커를 옮기지 않는다.
    assert!(!p.ripple_markers());
    p.apply(EditCommand::Extract {
        start: SeqFrame(24),
        end: SeqFrame(48),
    })
    .unwrap();
    assert_eq!(starts(&p), [30, 200]);
    p.undo();
    // 켜면 지운 구간의 마커는 지워지고 뒤의 마커는 당겨진다.
    p.set_ripple_markers(true);
    p.apply(EditCommand::Extract {
        start: SeqFrame(24),
        end: SeqFrame(48),
    })
    .unwrap();
    assert_eq!(starts(&p), [176]);
    p.undo();
    assert_eq!(starts(&p), [30, 200]);
    // 소스에서 12프레임을 100에 삽입하면 뒤의 마커가 밀린다.
    p.apply(EditCommand::Insert {
        asset: source,
        source_in: Tick(0),
        frames: 12,
        at: SeqFrame(100),
    })
    .unwrap();
    assert_eq!(starts(&p), [30, 212]);
    // 첫 클립의 끝을 6프레임 리플 다듬으면 뒤의 마커가 따라온다.
    let first = clips(&p, "V1")[0];
    p.apply(EditCommand::Trim {
        clip: first,
        edge: Edge::Out,
        delta: -6,
        ripple: true,
        linked: true,
    })
    .unwrap();
    assert_eq!(starts(&p), [30, 206]);
    p.undo();
    // 리플 삭제: 삽입한 클립(100–112)을 지우면 다시 200.
    let inserted = clips(&p, "V1")[1];
    p.apply(EditCommand::RippleDelete { clips: vec![inserted] }).unwrap();
    assert_eq!(starts(&p), [30, 200]);
    // 빈 구간 닫기: 클립을 지운 빈 구간(60–90)을 닫으면 그 뒤가 당겨지고 그 안의 마커는 지워진다.
    p.apply(EditCommand::AddEdit { at: SeqFrame(60) }).unwrap();
    p.apply(EditCommand::AddEdit { at: SeqFrame(90) }).unwrap();
    add(&mut p, 75);
    let middle: Vec<ClipId> = {
        let seq = p.sequence().unwrap();
        seq.clips().filter(|c| c.start == SeqFrame(60)).map(|c| c.id).collect()
    };
    p.apply(EditCommand::Clear { clips: middle }).unwrap();
    let v1 = p.sequence().unwrap().tracks().find(|t| t.name == "V1").unwrap().id;
    p.apply(EditCommand::CloseGap {
        track: v1,
        at: SeqFrame(70),
    })
    .unwrap();
    assert_eq!(starts(&p), [30, 170]);
    // 끄면 다시 그대로다.
    p.set_ripple_markers(false);
    p.apply(EditCommand::Insert {
        asset: source,
        source_in: Tick(0),
        frames: 12,
        at: SeqFrame(0),
    })
    .unwrap();
    assert_eq!(starts(&p), [30, 170]);
}

#[test]
fn ripple_markers_follow_close_gaps_and_paste_insert() {
    let mut p = loaded();
    p.set_ripple_markers(true);
    // 0–360 클립을 120–240만 남기면 빈 구간 0–120이 생긴다.
    p.apply(EditCommand::AddEdit { at: SeqFrame(120) }).unwrap();
    let head: Vec<ClipId> = p
        .sequence()
        .unwrap()
        .clips()
        .filter(|c| c.start == SeqFrame(0))
        .map(|c| c.id)
        .collect();
    p.apply(EditCommand::Clear { clips: head }).unwrap();
    add(&mut p, 60);
    add(&mut p, 150);
    p.apply(EditCommand::CloseGaps).unwrap();
    assert_eq!(starts(&p), [30]);
    // 삽입 붙여넣기는 붙여 넣는 자리 뒤의 마커를 민다.
    let clip = clips(&p, "V1")[0];
    let copied = p.sequence().unwrap().copy(&p.sequence().unwrap().linked(clip));
    p.apply(EditCommand::Paste {
        clipboard: copied,
        at: SeqFrame(0),
        insert: true,
    })
    .unwrap();
    assert_eq!(starts(&p), [270]);
}

#[test]
fn copy_paste_includes_sequence_markers() {
    let mut p = loaded();
    p.apply(EditCommand::AddEdit { at: SeqFrame(100) }).unwrap();
    let first = clips(&p, "V1")[0];
    let a = add(&mut p, 10);
    edit(
        &mut p,
        &[a],
        MarkerChange {
            name: Some("a".into()),
            ..Default::default()
        },
    )
    .unwrap();
    add(&mut p, 150);
    // 앱처럼: 꺼져 있으면 클립만 복사한다.
    let copy = |p: &Project| {
        let seq = p.sequence().unwrap();
        let chosen = seq.linked(first);
        let mut clipboard = seq.copy(&chosen);
        if p.copy_markers() {
            clipboard.markers = seq.copy_markers(&chosen);
        }
        clipboard
    };
    p.apply(EditCommand::Paste {
        clipboard: copy(&p),
        at: SeqFrame(500),
        insert: false,
    })
    .unwrap();
    assert_eq!(starts(&p), [10, 150], "off: markers stay behind");
    p.undo();
    p.set_copy_markers(true);
    let clipboard = copy(&p);
    assert_eq!(clipboard.markers.len(), 1, "only markers inside the copied span");
    p.apply(EditCommand::Paste {
        clipboard,
        at: SeqFrame(500),
        insert: false,
    })
    .unwrap();
    let markers = p.sequence().unwrap().markers();
    assert_eq!(starts(&p), [10, 150, 510]);
    assert_eq!(markers[2].name, "a");
    assert_ne!(markers[0].id, markers[2].id);
    // 설정은 저장하지 않는다(새로 연 프로젝트는 꺼진 채다).
    let reopened = Project::from_json(&p.to_json()).unwrap();
    assert!(!reopened.copy_markers() && !reopened.ripple_markers());
}

#[test]
fn marker_edits_on_a_locked_sequence_still_work() {
    // 트랙 잠금은 클립 편집만 막는다(마커는 시퀀스의 것이다).
    let mut p = loaded();
    let v1 = p.sequence().unwrap().tracks().find(|t| t.name == "V1").unwrap().id;
    p.apply(EditCommand::Track {
        track: v1,
        change: TrackChange::Lock(true),
    })
    .unwrap();
    let id = add(&mut p, 5);
    edit(
        &mut p,
        &[id],
        MarkerChange {
            name: Some("잠금".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(marker(&p, id).name, "잠금");
}
