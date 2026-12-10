//! 파일 ▸ 프로젝트 관리자(FilmCraft `crates/engine/src/project_manager.rs`): 쓰지 않는 항목 빼기, 통합할 구간과 핸들,
//! 새 프로젝트가 옮긴 파일을 가리키고 통합한 파일의 원본 시각을 당기기.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use katarina_core::{
    AudioStreamInfo, ClipId, EditCommand, FrameRate, MarkerOwner, MediaInfo, MediaKind, Moved, Project, SeqFrame,
    Subclip, Tick, VideoStreamInfo,
};

fn rate() -> FrameRate {
    FrameRate::new(30, 1).unwrap()
}

fn movie(name: &str, frames: i64) -> MediaInfo {
    MediaInfo {
        path: PathBuf::from(format!("/media/{name}.mov")),
        kind: MediaKind::Movie,
        frame_rate: rate(),
        frame_count: frames,
        video: Some(VideoStreamInfo {
            hdr: None,
            interlaced: false,
            pixel_aspect: None,
            index: 0,
            codec: "h264".into(),
            width: 640,
            height: 360,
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
        timecode: Some("01:00:00:00".into()),
        synthetic: None,
        identity: None,
        image_sequence: None,
    }
}

fn f(frames: i64) -> Tick {
    rate().frame_to_tick(frames)
}

/// "a"(300프레임)의 60~120프레임만 시퀀스에 남기고, 쓰지 않는 "b"를 더한다. "a"에는 90프레임에 소스 마커가 있다.
fn project() -> Project {
    let mut p = Project::new();
    p.load_media(movie("a", 300));
    for at in [60, 120] {
        p.apply(EditCommand::AddEdit { at: SeqFrame(at) }).unwrap();
    }
    let doomed: Vec<ClipId> = p.sequence().unwrap().video_tracks()[0]
        .clips()
        .iter()
        .filter(|c| c.start.0 != 60)
        .map(|c| c.id)
        .collect();
    for clip in doomed {
        p.apply(EditCommand::RippleDelete { clips: vec![clip] }).unwrap();
    }
    let a = p.assets()[0].id;
    p.apply(EditCommand::AddSourceMarker { asset: a, at: f(90) }).unwrap();
    p.apply(EditCommand::Import(movie("b", 100))).unwrap();
    p
}

#[test]
fn consolidate_keeps_the_used_range_with_handles_and_shifts_media_time() {
    let p = project();
    let seq = p.sequence().unwrap().id();
    let (a, b) = (p.assets()[0].id, p.assets()[1].id);
    let plan = p.manager_plan(&[seq], true, Some(10));
    assert_eq!(plan.excluded, [b]);
    assert_eq!(plan.files.len(), 1);
    assert_eq!(plan.files[0].path, PathBuf::from("/media/a.mov"));
    assert_eq!(plan.files[0].range, Some((f(50), f(130))));

    let info = movie("a-new", 80);
    let moved = HashMap::from([(
        PathBuf::from("/media/a.mov"),
        Moved {
            path: PathBuf::from("/out/a.mov"),
            consolidated: Some((info, f(50))),
            proxy: None,
        },
    )]);
    let copy = p.managed_copy(&plan, &moved);
    assert_eq!(copy.assets().len(), 1);
    let item = &copy.assets()[0];
    assert_eq!(item.info.path, PathBuf::from("/out/a.mov"));
    assert_eq!(item.info.frame_count, 80);
    // 타임코드는 구간의 시작만큼 뒤다.
    assert_eq!(item.start_timecode(), Some("01:00:01:20"));
    let clips: Vec<(i64, Tick)> = copy
        .sequence_by_id(seq)
        .unwrap()
        .clips()
        .map(|c| (c.start.0, c.source_in))
        .collect();
    assert_eq!(clips, [(0, f(10)), (0, f(10))]);
    let markers = copy.markers_of(MarkerOwner::Source(a)).unwrap();
    assert_eq!(markers.iter().map(|m| m.at).collect::<Vec<_>>(), [f(40)]);
    // 원래 프로젝트는 그대로다.
    assert_eq!(p.assets().len(), 2);
}

#[test]
fn collect_copies_every_file_and_subclips_widen_the_consolidated_range() {
    let mut p = project();
    let seq = p.sequence().unwrap().id();
    let a = p.assets()[0].id;
    p.apply(EditCommand::MakeSubclip {
        item: a,
        name: "뒤".into(),
        subclip: Subclip {
            start: f(100),
            end: f(200),
            restrict_trims: false,
        },
    })
    .unwrap();

    // 수집: 쓰지 않는 것도 남기면 두 파일 모두 통째로 복사한다(같은 파일의 하위 클립은 한 번).
    let plan = p.manager_plan(&[seq], false, None);
    assert!(plan.excluded.is_empty());
    let files: Vec<(&str, Option<(Tick, Tick)>)> =
        plan.files.iter().map(|f| (f.path.to_str().unwrap(), f.range)).collect();
    assert_eq!(files, [("/media/a.mov", None), ("/media/b.mov", None)]);
    let moved: HashMap<PathBuf, Moved> = plan
        .files
        .iter()
        .map(|f| {
            let name = f.path.file_name().unwrap();
            (
                f.path.clone(),
                Moved {
                    path: PathBuf::from("/out").join(name),
                    consolidated: None,
                    proxy: None,
                },
            )
        })
        .collect();
    let copy = p.managed_copy(&plan, &moved);
    let paths: Vec<&Path> = copy.assets().iter().map(|a| a.info.path.as_path()).collect();
    let out = |name: &str| Path::new("/out").join(name);
    assert_eq!(paths, [out("a.mov"), out("b.mov"), out("a.mov")]);
    // 원본 시각은 그대로다.
    let clip = copy.sequence_by_id(seq).unwrap().clips().next().unwrap().source_in;
    assert_eq!(clip, f(60));

    // 통합: 하위 클립의 구간까지 넓히고, 시퀀스가 쓰지 않는 "b"는 통째로 복사한다.
    let plan = p.manager_plan(&[seq], false, Some(0));
    let files: Vec<Option<(Tick, Tick)>> = plan.files.iter().map(|f| f.range).collect();
    assert_eq!(files, [Some((f(60), f(200))), None]);
    let moved = HashMap::from([(
        PathBuf::from("/media/a.mov"),
        Moved {
            path: PathBuf::from("/out/a.mov"),
            consolidated: Some((movie("a", 140), f(60))),
            proxy: None,
        },
    )]);
    let copy = p.managed_copy(&plan, &moved);
    let sub = copy.assets()[2].subclip.unwrap();
    assert_eq!((sub.start, sub.end), (f(40), f(140)));
    assert_eq!(copy.assets()[1].info.path, PathBuf::from("/media/b.mov"));
}
