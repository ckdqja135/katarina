//! 편집 명령, 되돌리기, 프로젝트 파일을 공개 API로 확인한다.

use std::path::PathBuf;

use katarina_core::{
    Align, AssetId, AudioStreamInfo, ClipId, Clipboard, Edge, EditCommand, EditError, Fade, FrameRate, Gap,
    HISTORY_LIMIT, Marks, MediaInfo, MediaKind, Mix, PlaceTrack, Project, ProjectFileError, RenderError,
    STILL_DEFAULT_SECONDS, SeqFrame, SrcFrame, Tick, TrackChange, TrackChannels, TrackId, TransitionKind,
    VideoStreamInfo,
};

fn fps30() -> FrameRate {
    FrameRate::new(30, 1).unwrap()
}

fn media(name: &str, frames: i64, audio: bool) -> MediaInfo {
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
        audio: audio.then(|| AudioStreamInfo {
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

/// 사진 한 장(PNG, `width`×`height`).
fn still(name: &str, width: u32, height: u32) -> MediaInfo {
    let mut info = media(name, 0, false);
    info.path = PathBuf::from(format!("/photos/{name}.png"));
    info.kind = MediaKind::Still;
    info.frame_rate = FrameRate::new(30_000, 1001).unwrap();
    let video = info.video.as_mut().unwrap();
    (video.width, video.height, video.codec) = (width, height, "png".into());
    info
}

/// 소리 파일(WAV, `sample_rate`Hz, `samples`개).
fn sound(name: &str, sample_rate: u32, samples: i64) -> MediaInfo {
    MediaInfo {
        path: PathBuf::from(format!("/music/{name}.wav")),
        kind: MediaKind::AudioOnly,
        frame_rate: FrameRate::new(sample_rate, 1).unwrap(),
        frame_count: samples,
        video: None,
        audio: Some(AudioStreamInfo {
            index: 0,
            codec: "pcm_s16le".into(),
            sample_rate,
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
    p.apply(EditCommand::Import(media("해변", 360, true))).unwrap();
    p
}

fn track(p: &Project, name: &str) -> TrackId {
    p.sequence().unwrap().tracks().find(|t| t.name == name).unwrap().id
}

/// 트랙의 클립 배치: (시작, 끝, 원본 번호, 소스 시작 프레임).
fn lane(p: &Project, name: &str) -> Vec<(i64, i64, u64, i64)> {
    let seq = p.sequence().unwrap();
    let t = seq.tracks().find(|t| t.name == name).unwrap();
    t.clips()
        .iter()
        .map(|c| (c.start.0, c.end().0, c.asset.0, fps30().tick_to_frame(c.source_in)))
        .collect()
}

fn ids_on(p: &Project, name: &str) -> Vec<ClipId> {
    let seq = p.sequence().unwrap();
    seq.tracks()
        .find(|t| t.name == name)
        .unwrap()
        .clips()
        .iter()
        .map(|c| c.id)
        .collect()
}

fn asset(p: &Project, n: usize) -> AssetId {
    p.assets()[n].id
}

fn ticks(frames: i64) -> Tick {
    fps30().frame_to_tick(frames)
}

/// 4초와 8초에서 나눈 프로젝트.
fn split_twice() -> Project {
    let mut p = loaded();
    p.apply(EditCommand::AddEdit { at: SeqFrame(120) }).unwrap();
    p.apply(EditCommand::AddEdit { at: SeqFrame(240) }).unwrap();
    p
}

fn target(p: &mut Project, name: &str, on: bool) {
    let t = track(p, name);
    p.apply(EditCommand::Track {
        track: t,
        change: TrackChange::Target(on),
    })
    .unwrap();
}

fn patch(p: &mut Project, name: &str, on: bool) {
    let t = track(p, name);
    p.apply(EditCommand::Track {
        track: t,
        change: TrackChange::Patch(on),
    })
    .unwrap();
}

fn set(p: &mut Project, name: &str, change: TrackChange) {
    let t = track(p, name);
    p.apply(EditCommand::Track { track: t, change }).unwrap();
}

/// V2에 원본 0의 `[0, frames)`를 `at`에 덮어쓴다.
fn put_on_v2(p: &mut Project, at: i64, frames: i64) {
    patch(p, "V2", true);
    patch(p, "A1", false);
    let a = asset(p, 0);
    p.apply(EditCommand::Overwrite {
        asset: a,
        source_in: Tick(0),
        frames,
        at: SeqFrame(at),
    })
    .unwrap();
    patch(p, "V1", true);
    patch(p, "A1", true);
}

/// A2에 원본 0의 소리 `[0, frames)`를 `at`에 덮어쓴다(영상 패치를 끄면 소리만 놓인다).
fn put_on_a2(p: &mut Project, at: i64, frames: i64) {
    patch(p, "A2", true);
    patch(p, "V1", false);
    let a = asset(p, 0);
    p.apply(EditCommand::Overwrite {
        asset: a,
        source_in: Tick(0),
        frames,
        at: SeqFrame(at),
    })
    .unwrap();
    patch(p, "A1", true);
    patch(p, "V1", true);
}

#[test]
fn import_makes_a_sequence_with_linked_video_and_sound() {
    let p = loaded();
    let seq = p.sequence().unwrap();
    assert_eq!(seq.video_tracks().len(), 3);
    assert_eq!(seq.audio_tracks().len(), 3);
    assert_eq!(
        seq.tracks().map(|t| t.name.as_str()).collect::<Vec<_>>(),
        ["V1", "V2", "V3", "A1", "A2", "A3"]
    );
    assert!(seq.tracks().all(|t| t.sync_lock && !t.locked && t.enabled));
    assert!(seq.tracks().all(|t| t.targeted), "every track is targeted");
    assert_eq!(
        seq.tracks()
            .filter(|t| t.patched)
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>(),
        ["V1", "A1"]
    );
    assert_eq!((seq.output().width, seq.output().frame_rate), (1280, fps30()));
    assert_eq!(seq.sample_rate(), 48_000);
    assert_eq!(lane(&p, "V1"), [(0, 360, 1, 0)]);
    assert_eq!(lane(&p, "A1"), [(0, 360, 1, 0)]);
    let v = ids_on(&p, "V1")[0];
    assert_eq!(seq.linked(v), [v, ids_on(&p, "A1")[0]]);
    assert_eq!(p.duration(), 360);
    assert_eq!(p.history().iter().map(|h| h.label).collect::<Vec<_>>(), ["가져오기"]);
    assert!(p.is_dirty());
    assert!(p.can_export());
}

#[test]
fn media_without_sound_goes_on_video_only_and_later_imports_only_join_the_project() {
    let mut p = Project::new();
    p.apply(EditCommand::Import(media("무음", 90, false))).unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 90, 1, 0)]);
    assert!(lane(&p, "A1").is_empty());
    assert!(!p.render_plan().unwrap().has_audio());

    p.apply(EditCommand::Import(media("두 번째", 60, false))).unwrap();
    assert_eq!(p.assets().len(), 2);
    assert_eq!(p.duration(), 90, "importing does not touch the sequence");
}

#[test]
fn add_edit_cuts_the_targeted_tracks_and_relinks_the_right_pieces() {
    let mut p = loaded();
    assert!(!p.can_add_edit(), "the playhead is at the clip start");
    p.set_playhead(SeqFrame(120));
    assert!(p.can_add_edit());
    p.apply(EditCommand::AddEdit { at: p.playhead() }).unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 120, 1, 0), (120, 360, 1, 120)]);
    assert_eq!(lane(&p, "A1"), [(0, 120, 1, 0), (120, 360, 1, 120)]);
    let seq = p.sequence().unwrap();
    let (v, a) = (ids_on(&p, "V1"), ids_on(&p, "A1"));
    assert_eq!(seq.linked(v[0]), [v[0], a[0]]);
    assert_eq!(seq.linked(v[1]), [v[1], a[1]]);
    assert_eq!(p.duration(), 360);
    assert!(!p.can_add_edit());
    assert_eq!(
        p.apply(EditCommand::AddEdit { at: SeqFrame(120) }),
        Err(EditError::AtClipBoundary(SeqFrame(120)))
    );
    assert_eq!(
        p.apply(EditCommand::AddEdit { at: SeqFrame(400) }),
        Err(EditError::NoClipAt(SeqFrame(400)))
    );

    // 대상이 아닌 트랙은 자르지 않는다.
    target(&mut p, "A1", false);
    p.apply(EditCommand::AddEdit { at: SeqFrame(200) }).unwrap();
    assert_eq!(lane(&p, "V1").len(), 3);
    assert_eq!(lane(&p, "A1").len(), 2);
}

#[test]
fn add_edit_to_all_tracks_ignores_targets_and_preview_changes_nothing() {
    let mut p = loaded();
    target(&mut p, "V1", false);
    target(&mut p, "A1", false);
    p.set_playhead(SeqFrame(90));
    assert!(!p.can_add_edit());
    assert!(p.can_add_edit_all_tracks());
    // 미리 보기는 결과만 돌려주고 프로젝트는 그대로다.
    let preview = p.preview(EditCommand::AddEditAllTracks { at: SeqFrame(90) }).unwrap();
    assert_eq!(preview.video_tracks()[0].clips().len(), 2);
    assert_eq!(lane(&p, "V1").len(), 1);
    assert_eq!(p.history().len(), 1);
    p.apply(EditCommand::AddEditAllTracks { at: SeqFrame(90) }).unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 90, 1, 0), (90, 360, 1, 90)]);
    assert_eq!(lane(&p, "A1"), [(0, 90, 1, 0), (90, 360, 1, 90)]);
    assert_eq!(p.history().last().unwrap().label, "모든 트랙에 편집점 추가");
    set(&mut p, "A1", TrackChange::Lock(true));
    p.set_playhead(SeqFrame(200));
    p.apply(EditCommand::AddEditAllTracks { at: SeqFrame(200) }).unwrap();
    assert_eq!(lane(&p, "V1").len(), 3);
    assert_eq!(lane(&p, "A1").len(), 2, "locked tracks are not cut");
}

#[test]
fn source_patches_choose_where_media_lands_and_stay_out_of_history() {
    let mut p = loaded();
    let patched = |p: &Project| -> Vec<String> {
        let seq = p.sequence().unwrap();
        seq.tracks().filter(|t| t.patched).map(|t| t.name.clone()).collect()
    };
    // 패치는 비디오와 오디오에 하나씩: V2를 패치하면 V1은 풀린다.
    patch(&mut p, "V2", true);
    assert_eq!(patched(&p), ["V2", "A1"]);
    // 영상 패치를 끄면 소리만 놓인다.
    patch(&mut p, "V2", false);
    let a = asset(&p, 0);
    p.apply(EditCommand::Overwrite {
        asset: a,
        source_in: Tick(0),
        frames: 30,
        at: SeqFrame(400),
    })
    .unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 360, a.0, 0)]);
    assert_eq!(lane(&p, "A1"), [(0, 360, a.0, 0), (400, 430, a.0, 0)]);
    // 패치와 대상은 작업 내역에 없고, 되돌려도 그대로다.
    target(&mut p, "A2", false);
    assert_eq!(
        p.history().iter().map(|h| h.label).collect::<Vec<_>>(),
        ["가져오기", "덮어쓰기"]
    );
    p.undo();
    assert_eq!(patched(&p), ["A1"]);
    assert!(!p.sequence().unwrap().tracks().any(|t| t.name == "A2" && t.targeted));
    p.redo();
    assert_eq!(patched(&p), ["A1"]);
    // 둘 다 패치가 없으면 놓을 곳이 없다.
    patch(&mut p, "A1", false);
    assert_eq!(
        p.apply(EditCommand::Insert {
            asset: a,
            source_in: Tick(0),
            frames: 30,
            at: SeqFrame(0),
        }),
        Err(EditError::NoSourcePatch)
    );
}

#[test]
fn the_razor_cuts_a_clip_and_its_partner() {
    let mut p = loaded();
    let v = ids_on(&p, "V1")[0];
    p.apply(EditCommand::Razor {
        clip: v,
        at: SeqFrame(45),
    })
    .unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 45, 1, 0), (45, 360, 1, 45)]);
    assert_eq!(lane(&p, "A1"), [(0, 45, 1, 0), (45, 360, 1, 45)]);
    assert_eq!(p.playhead(), SeqFrame(0), "the razor does not move the playhead");
    assert_eq!(
        p.apply(EditCommand::Razor {
            clip: v,
            at: SeqFrame(45)
        }),
        Err(EditError::AtClipBoundary(SeqFrame(45)))
    );
}

#[test]
fn ripple_delete_closes_the_gap_and_moves_the_playhead() {
    for (before, after) in [(60, 60), (120, 120), (200, 120), (240, 120), (300, 180), (360, 240)] {
        let mut p = split_twice();
        let middle = ids_on(&p, "V1")[1];
        p.select(Some(middle));
        assert_eq!(p.selection().len(), 2, "the linked sound is selected too");
        p.set_playhead(SeqFrame(before));
        p.apply(EditCommand::RippleDelete {
            clips: p.selection().to_vec(),
        })
        .unwrap();
        assert_eq!(p.playhead(), SeqFrame(after), "playhead {before}");
        assert_eq!(lane(&p, "V1"), [(0, 120, 1, 0), (120, 240, 1, 240)]);
        assert_eq!(lane(&p, "A1"), [(0, 120, 1, 0), (120, 240, 1, 240)]);
        assert!(p.selection().is_empty());
    }
}

#[test]
fn ripple_delete_is_refused_where_another_track_has_clips_unless_it_is_not_sync_locked() {
    let mut p = split_twice();
    put_on_v2(&mut p, 150, 20);
    let middle = ids_on(&p, "V1")[1];
    let before = (lane(&p, "V1"), lane(&p, "V2"), p.history().len());
    let v2 = track(&p, "V2");
    assert_eq!(
        p.apply(EditCommand::RippleDelete { clips: vec![middle] }),
        Err(EditError::Blocked(v2))
    );
    assert_eq!((lane(&p, "V1"), lane(&p, "V2"), p.history().len()), before);

    set(&mut p, "V2", TrackChange::SyncLock(false));
    p.apply(EditCommand::RippleDelete { clips: vec![middle] }).unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 120, 1, 0), (120, 240, 1, 240)]);
    assert_eq!(
        lane(&p, "V2"),
        [(150, 170, 1, 0)],
        "a track without sync lock stays put"
    );
}

#[test]
fn clear_leaves_a_gap_that_plays_as_black_and_silence() {
    let mut p = split_twice();
    let middle = ids_on(&p, "V1")[1];
    p.apply(EditCommand::Clear { clips: vec![middle] }).unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 120, 1, 0), (240, 360, 1, 240)]);
    assert_eq!(lane(&p, "A1"), [(0, 120, 1, 0), (240, 360, 1, 240)]);
    assert_eq!(p.duration(), 360);
    let plan = p.render_plan().unwrap();
    assert_eq!(plan.segments.len(), 3);
    assert!(plan.segments[1].is_gap());
    assert_eq!(
        (plan.segments[1].seq_start, plan.segments[1].frames()),
        (SeqFrame(120), 120)
    );
    assert_eq!(plan.to_source(SeqFrame(150)), None, "nothing shows in the gap");
    assert_eq!(plan.audio.len(), 1);
    assert!(plan.audio[0].segments[1].is_gap(), "the sound has the same gap");
    assert!(p.can_export());
}

#[test]
fn insert_pushes_later_clips_on_sync_locked_tracks_but_not_on_locked_ones() {
    let mut p = loaded();
    p.apply(EditCommand::Import(media("카페", 60, true))).unwrap();
    put_on_v2(&mut p, 300, 30);
    set(&mut p, "V2", TrackChange::Lock(true));
    let cafe = asset(&p, 1);
    p.set_playhead(SeqFrame(120));
    p.apply(EditCommand::Insert {
        asset: cafe,
        source_in: Tick(0),
        frames: 60,
        at: p.playhead(),
    })
    .unwrap();
    let c = cafe.0;
    assert_eq!(lane(&p, "V1"), [(0, 120, 1, 0), (120, 180, c, 0), (180, 420, 1, 120)]);
    assert_eq!(lane(&p, "A1"), [(0, 120, 1, 0), (120, 180, c, 0), (180, 420, 1, 120)]);
    assert_eq!(lane(&p, "V2"), [(300, 330, 1, 0)], "a locked track is not pushed");
    assert_eq!(
        p.playhead(),
        SeqFrame(180),
        "the playhead goes to the end of the inserted clip"
    );
    assert_eq!(p.duration(), 420);

    let plan = p.render_plan().unwrap();
    assert_eq!(plan.to_source(SeqFrame(119)), Some((AssetId(1), SrcFrame(119))));
    assert_eq!(plan.to_source(SeqFrame(120)), Some((cafe, SrcFrame(0))));
    assert_eq!(plan.to_source(SeqFrame(179)), Some((cafe, SrcFrame(59))));
    // V2가 V1을 가린다.
    assert_eq!(plan.to_source(SeqFrame(300)), Some((AssetId(1), SrcFrame(0))));
    assert_eq!(plan.to_source(SeqFrame(330)), Some((AssetId(1), SrcFrame(270))));
}

#[test]
fn overwrite_replaces_the_range_without_pushing() {
    let mut p = loaded();
    p.apply(EditCommand::Import(media("카페", 60, true))).unwrap();
    let cafe = asset(&p, 1);
    p.apply(EditCommand::Overwrite {
        asset: cafe,
        source_in: ticks(10),
        frames: 40,
        at: SeqFrame(100),
    })
    .unwrap();
    let c = cafe.0;
    assert_eq!(lane(&p, "V1"), [(0, 100, 1, 0), (100, 140, c, 10), (140, 360, 1, 140)]);
    assert_eq!(lane(&p, "A1"), [(0, 100, 1, 0), (100, 140, c, 10), (140, 360, 1, 140)]);
    assert_eq!(p.duration(), 360);
    assert_eq!(p.playhead(), SeqFrame(140));
    // 원본보다 긴 구간은 넣지 않는다.
    assert_eq!(
        p.apply(EditCommand::Overwrite {
            asset: cafe,
            source_in: ticks(30),
            frames: 40,
            at: SeqFrame(0),
        }),
        Err(EditError::SourceRange(cafe))
    );
}

#[test]
fn placing_on_chosen_tracks_overwrites_or_inserts_there_and_keeps_the_playhead() {
    let mut p = loaded();
    p.apply(EditCommand::Import(media("카페", 60, true))).unwrap();
    p.apply(EditCommand::Import(sound("종소리", 48_000, 48_000))).unwrap();
    let (cafe, bell) = (asset(&p, 1), asset(&p, 2));
    p.set_playhead(SeqFrame(10));
    // 덮어쓰기: 영상은 V2, 소리는 A2의 100프레임에 놓이고 서로 연결된다. 다른 트랙은 그대로고,
    // 놓은 클립이 선택되며 재생 헤드는 움직이지 않는다(FilmCraft와 같다).
    p.apply(EditCommand::Place {
        asset: cafe,
        source_in: ticks(10),
        frames: 40,
        at: SeqFrame(100),
        video: Some(PlaceTrack::Track(track(&p, "V2"))),
        audio: Some(PlaceTrack::Track(track(&p, "A2"))),
        insert: false,
    })
    .unwrap();
    let c = cafe.0;
    assert_eq!(lane(&p, "V2"), [(100, 140, c, 10)]);
    assert_eq!(lane(&p, "A2"), [(100, 140, c, 10)]);
    assert_eq!(lane(&p, "V1"), [(0, 360, 1, 0)]);
    let placed = [ids_on(&p, "V2")[0], ids_on(&p, "A2")[0]];
    assert_eq!(p.selection(), placed);
    let link = |id| p.sequence().unwrap().clip(id).unwrap().1.link;
    assert!(link(placed[0]).is_some() && link(placed[0]) == link(placed[1]));
    assert_eq!(p.playhead(), SeqFrame(10));

    // 삽입: 소리만 있는 원본은 비디오 트랙을 건너뛰고 A1에 들어가며, 동기화 잠금된 트랙의 뒤쪽을 민다.
    p.apply(EditCommand::Place {
        asset: bell,
        source_in: Tick(0),
        frames: 30,
        at: SeqFrame(200),
        video: Some(PlaceTrack::Track(track(&p, "V1"))),
        audio: Some(PlaceTrack::Track(track(&p, "A1"))),
        insert: true,
    })
    .unwrap();
    let b = bell.0;
    assert_eq!(lane(&p, "A1"), [(0, 200, 1, 0), (200, 230, b, 0), (230, 390, 1, 200)]);
    assert_eq!(lane(&p, "V1"), [(0, 200, 1, 0), (230, 390, 1, 200)]);
    assert_eq!(lane(&p, "V2"), [(100, 140, c, 10)]);
    assert_eq!(p.playhead(), SeqFrame(10));

    // 잠긴 트랙과 종류가 다른 트랙에는 놓지 않는다.
    set(&mut p, "V3", TrackChange::Lock(true));
    let on = |video: &str, audio: &str, p: &Project| EditCommand::Place {
        asset: cafe,
        source_in: Tick(0),
        frames: 30,
        at: SeqFrame(0),
        video: Some(PlaceTrack::Track(track(p, video))),
        audio: Some(PlaceTrack::Track(track(p, audio))),
        insert: false,
    };
    let locked = on("V3", "A3", &p);
    assert_eq!(p.apply(locked), Err(EditError::TrackLocked(track(&p, "V3"))));
    let swapped = on("A3", "V3", &p);
    assert_eq!(p.apply(swapped), Err(EditError::NoSuchTrack));

    // 새 트랙: 영상은 V3 위에 V4를, 소리는 A3 아래에 A4를 만들어 놓는다. 되돌리면 트랙도 없어진다.
    p.apply(EditCommand::Place {
        asset: cafe,
        source_in: Tick(0),
        frames: 30,
        at: SeqFrame(50),
        video: Some(PlaceTrack::New),
        audio: Some(PlaceTrack::New),
        insert: false,
    })
    .unwrap();
    assert_eq!(lane(&p, "V4"), [(50, 80, c, 0)]);
    assert_eq!(lane(&p, "A4"), [(50, 80, c, 0)]);
    let seq = p.sequence().unwrap();
    assert_eq!((seq.video_tracks().len(), seq.audio_tracks().len()), (4, 4));
    // 소리만 있는 원본은 새 비디오 트랙을 만들지 않는다.
    p.apply(EditCommand::Place {
        asset: bell,
        source_in: Tick(0),
        frames: 30,
        at: SeqFrame(0),
        video: Some(PlaceTrack::New),
        audio: Some(PlaceTrack::New),
        insert: false,
    })
    .unwrap();
    let seq = p.sequence().unwrap();
    assert_eq!((seq.video_tracks().len(), seq.audio_tracks().len()), (4, 5));
    assert_eq!(lane(&p, "A5"), [(0, 30, b, 0)]);
    p.undo();
    p.undo();
    let seq = p.sequence().unwrap();
    assert_eq!((seq.video_tracks().len(), seq.audio_tracks().len()), (3, 3));
}

#[test]
fn copied_clips_paste_on_the_same_tracks_at_the_playhead() {
    let mut p = loaded();
    put_on_v2(&mut p, 300, 30);
    let (v1, a1, v2) = (ids_on(&p, "V1")[0], ids_on(&p, "A1")[0], ids_on(&p, "V2")[0]);
    let seq = p.sequence().unwrap();
    let clipboard = seq.copy(&[v1, a1, v2]);
    assert_eq!(clipboard.clips.len(), 3);

    // 덮어쓰기: 같은 트랙의 400에 놓이고, 붙여 넣은 클립끼리만 연결된다. 붙여 넣은 클립이
    // 선택되고 재생 헤드는 끝으로 간다.
    p.apply(EditCommand::Paste {
        clipboard: clipboard.clone(),
        at: SeqFrame(400),
        insert: false,
    })
    .unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 360, 1, 0), (400, 760, 1, 0)]);
    assert_eq!(lane(&p, "A1"), [(0, 360, 1, 0), (400, 760, 1, 0)]);
    assert_eq!(lane(&p, "V2"), [(300, 330, 1, 0), (700, 730, 1, 0)]);
    let seq = p.sequence().unwrap();
    let link = |id| seq.clip(id).unwrap().1.link;
    let (new_v1, new_a1) = (ids_on(&p, "V1")[1], ids_on(&p, "A1")[1]);
    assert!(link(new_v1).is_some() && link(new_v1) == link(new_a1) && link(new_v1) != link(v1));
    assert_eq!(p.selection().len(), 3);
    assert_eq!(p.playhead(), SeqFrame(760));
    assert_eq!(p.history().last().unwrap().label, "붙여넣기");

    // 삽입: 100에서 자르고 동기화 잠금된 트랙의 뒤쪽을 붙여 넣는 길이(360)만큼 민다.
    let just_v1 = p.sequence().unwrap().copy(&[v1]);
    p.apply(EditCommand::Paste {
        clipboard: just_v1,
        at: SeqFrame(100),
        insert: true,
    })
    .unwrap();
    assert_eq!(
        lane(&p, "V1"),
        [(0, 100, 1, 0), (100, 460, 1, 0), (460, 720, 1, 100), (760, 1120, 1, 0)]
    );
    assert_eq!(lane(&p, "A1"), [(0, 100, 1, 0), (460, 720, 1, 100), (760, 1120, 1, 0)]);
    assert_eq!(p.history().last().unwrap().label, "삽입 붙여넣기");

    // 잠긴 트랙에는 붙여 넣지 않고, 빈 클립보드는 거부한다.
    set(&mut p, "V2", TrackChange::Lock(true));
    let on_v2 = p.sequence().unwrap().copy(&[v2]);
    assert_eq!(
        p.apply(EditCommand::Paste {
            clipboard: on_v2,
            at: SeqFrame(0),
            insert: false,
        }),
        Err(EditError::TrackLocked(track(&p, "V2")))
    );
    assert_eq!(
        p.apply(EditCommand::Paste {
            clipboard: Clipboard::default(),
            at: SeqFrame(0),
            insert: false,
        }),
        Err(EditError::EmptyClipboard)
    );

    // 잘라내기는 지우기처럼 간격을 남긴다.
    p.apply(EditCommand::Cut { clips: vec![v1, a1] }).unwrap();
    assert_eq!(
        lane(&p, "V1"),
        [(100, 460, 1, 0), (460, 720, 1, 100), (760, 1120, 1, 0)]
    );
    assert_eq!(p.history().last().unwrap().label, "잘라내기");
}

#[test]
fn disabled_clips_keep_their_place_but_are_not_seen_or_heard() {
    let mut p = loaded();
    put_on_v2(&mut p, 100, 30);
    let (v1, a1, v2) = (ids_on(&p, "V1")[0], ids_on(&p, "A1")[0], ids_on(&p, "V2")[0]);
    let source = asset(&p, 0);
    // V2를 끄면 그 자리에 V1이 보인다.
    p.apply(EditCommand::Enable { clips: vec![v2] }).unwrap();
    assert_eq!(p.history().last().unwrap().label, "사용");
    let plan = p.render_plan().unwrap();
    assert_eq!(plan.to_source(SeqFrame(110)), Some((source, SrcFrame(110))));
    // V1과 A1도 끄면 검은 화면에 소리가 없고, 길이는 그대로다.
    p.apply(EditCommand::Enable { clips: vec![v1, a1] }).unwrap();
    let plan = p.render_plan().unwrap();
    assert_eq!(plan.to_source(SeqFrame(10)), None);
    assert!(plan.audio.is_empty());
    assert_eq!(p.duration(), 360);
    // 나눈 조각도 꺼진 채로 남고, 다시 켜면 돌아온다.
    p.apply(EditCommand::AddEdit { at: SeqFrame(200) }).unwrap();
    let seq = p.sequence().unwrap();
    assert!(seq.clips().all(|c| c.disabled));
    let all: Vec<ClipId> = seq.clips().map(|c| c.id).collect();
    p.apply(EditCommand::Enable { clips: all }).unwrap();
    let plan = p.render_plan().unwrap();
    assert_eq!(plan.to_source(SeqFrame(110)), Some((source, SrcFrame(10))));
    assert_eq!(plan.audio.len(), 1);
    // 잠긴 트랙의 클립은 바꾸지 않는다.
    set(&mut p, "V2", TrackChange::Lock(true));
    assert_eq!(
        p.apply(EditCommand::Enable { clips: vec![v2] }),
        Err(EditError::TrackLocked(track(&p, "V2")))
    );
}

#[test]
fn markers_are_added_cleared_undone_and_saved_but_do_not_ripple() {
    let mut p = split_twice();
    let at = |p: &Project| -> Vec<i64> { p.sequence().unwrap().markers().iter().map(|m| m.at.0).collect() };
    p.apply(EditCommand::AddMarker { at: SeqFrame(200) }).unwrap();
    p.apply(EditCommand::AddMarker { at: SeqFrame(30) }).unwrap();
    assert_eq!(at(&p), [30, 200]);
    assert_eq!(p.history().last().unwrap().label, "마커 추가");
    // 마커가 없는 자리는 지울 것이 없다.
    assert_eq!(
        p.apply(EditCommand::ClearMarker { at: SeqFrame(50) }),
        Err(EditError::NoMarker)
    );
    p.apply(EditCommand::ClearMarker { at: SeqFrame(30) }).unwrap();
    assert_eq!(at(&p), [200]);
    p.undo();
    assert_eq!(at(&p), [30, 200]);
    // 리플 삭제로 클립이 당겨져도 마커는 그 자리에 있다.
    let first = ids_on(&p, "V1")[0];
    p.apply(EditCommand::RippleDelete { clips: vec![first] }).unwrap();
    assert_eq!(at(&p), [30, 200]);
    // 저장했다 열어도 남는다.
    let reopened = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(at(&reopened), [30, 200]);
    p.apply(EditCommand::ClearMarkers).unwrap();
    assert!(at(&p).is_empty());
    assert_eq!(p.apply(EditCommand::ClearMarkers), Err(EditError::NoMarker));
}

#[test]
fn media_with_another_rate_size_or_no_sound_mixes_into_the_sequence() {
    let mut p = loaded();
    let mut film = media("24fps", 48, true);
    film.frame_rate = FrameRate::new(24, 1).unwrap();
    let mut phone = media("세로", 60, true);
    let video = phone.video.as_mut().unwrap();
    (video.width, video.height) = (720, 1280);
    let silent = media("무음", 30, false);
    for info in [film, phone, silent] {
        p.apply(EditCommand::Import(info)).unwrap();
    }
    let (film, phone, silent) = (asset(&p, 1), asset(&p, 2), asset(&p, 3));
    // 24fps 원본 2초(시퀀스 60프레임)를 맨 앞에 넣는다.
    p.apply(EditCommand::Insert {
        asset: film,
        source_in: Tick(0),
        frames: 60,
        at: SeqFrame(0),
    })
    .unwrap();
    p.apply(EditCommand::Insert {
        asset: phone,
        source_in: Tick(0),
        frames: 60,
        at: SeqFrame(60),
    })
    .unwrap();
    p.apply(EditCommand::Insert {
        asset: silent,
        source_in: Tick(0),
        frames: 30,
        at: SeqFrame(120),
    })
    .unwrap();
    assert_eq!(p.duration(), 510);
    let plan = p.render_plan().unwrap();
    // 원본 위치는 시퀀스 프레임 격자로 센다(24fps 원본의 1초는 30번째).
    assert_eq!(plan.to_source(SeqFrame(30)), Some((film, SrcFrame(30))));
    assert_eq!(plan.to_source(SeqFrame(90)), Some((phone, SrcFrame(30))));
    assert_eq!(plan.to_source(SeqFrame(140)), Some((silent, SrcFrame(20))));
    assert_eq!(plan.to_source(SeqFrame(150)), Some((AssetId(1), SrcFrame(0))));
    // 소리가 없는 원본의 자리는 무음이다.
    let sound = &plan.audio[0].segments;
    let at = |f: i64| sound.iter().find(|s| s.seq_start.0 <= f && f < s.seq_end().0).unwrap();
    assert!(at(140).is_gap());
    assert_eq!(at(30).asset, Some(film));
    // 넣은 원본보다 긴 구간은 넣지 않는다(24fps 48프레임 = 2초 = 시퀀스 60프레임).
    assert_eq!(
        p.apply(EditCommand::Insert {
            asset: film,
            source_in: Tick(0),
            frames: 61,
            at: SeqFrame(0),
        }),
        Err(EditError::SourceRange(film))
    );
}

#[test]
fn muted_solo_and_disabled_audio_tracks_decide_what_is_heard() {
    let mut p = loaded();
    put_on_a2(&mut p, 0, 90);
    let heard = |p: &Project| {
        p.render_plan()
            .unwrap()
            .audio
            .iter()
            .map(|lane| lane.segments.iter().filter(|s| !s.is_gap()).count())
            .collect::<Vec<_>>()
    };
    assert_eq!(heard(&p), [1, 1], "A1 and A2 both play");
    set(&mut p, "A1", TrackChange::Mute(true));
    assert_eq!(heard(&p), [1]);
    set(&mut p, "A1", TrackChange::Solo(true));
    // 솔로여도 음소거한 트랙은 들리지 않는다(FilmCraft `solo_and_mute_logic`).
    assert!(
        heard(&p).is_empty(),
        "a soloed but muted track is silent, and so are the others"
    );
    set(&mut p, "A1", TrackChange::Mute(false));
    assert_eq!(heard(&p), [1], "a solo track plays, and only it");
    let plan = p.render_plan().unwrap();
    assert_eq!(plan.audio[0].segments[0].frames(), 360, "it is the A1 track");
    set(&mut p, "A1", TrackChange::Enable(false));
    assert_eq!(heard(&p), [1], "a disabled solo track is silent, so the others play");
    set(&mut p, "A2", TrackChange::Mute(true));
    assert!(!p.render_plan().unwrap().has_audio());
}

#[test]
fn lift_leaves_a_gap_and_extract_closes_it() {
    let mut p = loaded();
    p.apply(EditCommand::Lift {
        start: SeqFrame(100),
        end: SeqFrame(150),
    })
    .unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 100, 1, 0), (150, 360, 1, 150)]);
    assert_eq!(lane(&p, "A1"), [(0, 100, 1, 0), (150, 360, 1, 150)]);

    let mut p = loaded();
    p.set_playhead(SeqFrame(200));
    p.apply(EditCommand::Extract {
        start: SeqFrame(100),
        end: SeqFrame(150),
    })
    .unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 100, 1, 0), (100, 310, 1, 150)]);
    assert_eq!(lane(&p, "A1"), [(0, 100, 1, 0), (100, 310, 1, 150)]);
    assert_eq!(
        p.playhead(),
        SeqFrame(100),
        "the playhead goes to the start of the range"
    );
    assert_eq!(
        p.apply(EditCommand::Extract {
            start: SeqFrame(10),
            end: SeqFrame(10),
        }),
        Err(EditError::EmptyRange)
    );
}

#[test]
fn moving_overwrites_at_the_destination_and_can_change_tracks() {
    let mut p = loaded();
    p.apply(EditCommand::AddEdit { at: SeqFrame(120) }).unwrap();
    let first = ids_on(&p, "V1")[0];
    let pair = p.sequence().unwrap().linked(first);
    // [0, 120)을 300으로 옮기면 [300, 360)과 60프레임 겹쳐 그만큼 섞인다(경계는 가운데 330).
    p.apply(EditCommand::Move {
        clips: pair.clone(),
        delta: 300,
        video_tracks: 0,
        audio_tracks: 0,
        insert: false,
        copy: false,
    })
    .unwrap();
    assert_eq!(lane(&p, "V1"), [(120, 330, 1, 120), (330, 420, 1, 30)]);
    assert_eq!(lane(&p, "A1"), [(120, 330, 1, 120), (330, 420, 1, 30)]);
    assert_eq!(fades_on(&p, "V1"), [(300, 360, 330, true, true)]);

    // 영상은 V2로, 소리는 A1에 그대로.
    p.apply(EditCommand::Move {
        clips: pair,
        delta: 0,
        video_tracks: 1,
        audio_tracks: 0,
        insert: false,
        copy: false,
    })
    .unwrap();
    assert_eq!(lane(&p, "V2"), [(330, 420, 1, 30)]);
    assert_eq!(lane(&p, "V1"), [(120, 330, 1, 120)]);
    assert_eq!(lane(&p, "A1"), [(120, 330, 1, 120), (330, 420, 1, 30)]);
    assert!(fades_on(&p, "V1").is_empty(), "짝이 다른 트랙으로 가면 전환은 사라진다");

    assert_eq!(
        p.apply(EditCommand::Move {
            clips: vec![first],
            delta: -400,
            video_tracks: 0,
            audio_tracks: 0,
            insert: false,
            copy: false,
        }),
        Err(EditError::BeforeStart)
    );
    assert_eq!(
        p.apply(EditCommand::Move {
            clips: vec![first],
            delta: 0,
            video_tracks: 5,
            audio_tracks: 0,
            insert: false,
            copy: false,
        }),
        Err(EditError::NoSuchTrack)
    );
}

#[test]
fn moves_can_insert_copy_or_leave_the_partner_behind() {
    let mut p = split_twice();
    let seq = p.sequence().unwrap();
    let last = ids_on(&p, "V1")[2];
    let pair = seq.linked(last);
    // ⌘를 누르고 놓으면 삽입: [240, 360)을 0으로 옮기면 원래 자리는 비고, 0부터 뒤가 밀린다.
    p.apply(EditCommand::Move {
        clips: pair.clone(),
        delta: -240,
        video_tracks: 0,
        audio_tracks: 0,
        insert: true,
        copy: false,
    })
    .unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 120, 1, 240), (120, 240, 1, 0), (240, 360, 1, 120)]);
    assert_eq!(lane(&p, "A1"), lane(&p, "V1"));
    assert_eq!(p.selection(), pair, "the moved clips stay selected");
    assert_eq!(p.history().last().unwrap().label, "클립 이동");

    // ⌥를 누르고 놓으면 복사: 원래 클립은 그대로이고 복사본끼리 연결된다.
    p.apply(EditCommand::Move {
        clips: pair.clone(),
        delta: 360,
        video_tracks: 1,
        audio_tracks: 1,
        insert: false,
        copy: true,
    })
    .unwrap();
    assert_eq!(lane(&p, "V1").len(), 3);
    assert_eq!(lane(&p, "V2"), [(360, 480, 1, 240)]);
    assert_eq!(lane(&p, "A2"), [(360, 480, 1, 240)]);
    let copies = p.selection().to_vec();
    assert_eq!(copies.len(), 2);
    assert!(copies.iter().all(|c| !pair.contains(c)));
    assert_eq!(p.sequence().unwrap().linked(copies[0]), copies);
    assert_eq!(p.history().last().unwrap().label, "클립 복사");

    // 영상만 옮기면 소리는 남는다(연결은 그대로).
    let video = ids_on(&p, "V2")[0];
    p.apply(EditCommand::Move {
        clips: vec![video],
        delta: 30,
        video_tracks: 0,
        audio_tracks: 0,
        insert: false,
        copy: false,
    })
    .unwrap();
    assert_eq!(lane(&p, "V2"), [(390, 510, 1, 240)]);
    assert_eq!(lane(&p, "A2"), [(360, 480, 1, 240)]);
}

#[test]
fn an_unlinked_trim_changes_only_one_side() {
    let mut p = loaded();
    let v = ids_on(&p, "V1")[0];
    p.apply(EditCommand::Trim {
        clip: v,
        edge: Edge::Out,
        delta: -60,
        ripple: false,
        linked: false,
    })
    .unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 300, 1, 0)]);
    assert_eq!(lane(&p, "A1"), [(0, 360, 1, 0)]);
}

#[test]
fn regular_trims_leave_gaps_and_stop_at_neighbours_and_the_source() {
    let mut p = loaded();
    p.apply(EditCommand::AddEdit { at: SeqFrame(120) }).unwrap();
    let (first, second) = (ids_on(&p, "V1")[0], ids_on(&p, "V1")[1]);
    let trim = |p: &mut Project, clip, edge, delta| {
        p.apply(EditCommand::Trim {
            clip,
            edge,
            delta,
            ripple: false,
            linked: true,
        })
    };
    trim(&mut p, first, Edge::Out, -20).unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 100, 1, 0), (120, 360, 1, 120)]);
    assert_eq!(
        lane(&p, "A1"),
        [(0, 100, 1, 0), (120, 360, 1, 120)],
        "the sound follows"
    );
    assert_eq!(trim(&mut p, first, Edge::Out, 30), Err(EditError::Overlap(first)));
    trim(&mut p, second, Edge::In, 10).unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 100, 1, 0), (130, 360, 1, 130)]);
    assert_eq!(trim(&mut p, second, Edge::Out, 1), Err(EditError::OutOfSource(second)));
    assert_eq!(trim(&mut p, first, Edge::In, -1), Err(EditError::OutOfSource(first)));
    assert_eq!(trim(&mut p, first, Edge::In, 100), Err(EditError::TooShort(first)));
}

#[test]
fn ripple_trims_push_and_pull_the_clips_after() {
    let mut p = loaded();
    p.apply(EditCommand::AddEdit { at: SeqFrame(120) }).unwrap();
    let (first, second) = (ids_on(&p, "V1")[0], ids_on(&p, "V1")[1]);
    p.apply(EditCommand::Trim {
        clip: first,
        edge: Edge::Out,
        delta: -20,
        ripple: true,
        linked: true,
    })
    .unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 100, 1, 0), (100, 340, 1, 120)]);
    assert_eq!(lane(&p, "A1"), [(0, 100, 1, 0), (100, 340, 1, 120)]);
    // 시작을 리플로 다듬으면 클립 자리는 그대로이고 뒤가 당겨진다.
    p.apply(EditCommand::Trim {
        clip: second,
        edge: Edge::In,
        delta: 30,
        ripple: true,
        linked: true,
    })
    .unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 100, 1, 0), (100, 310, 1, 150)]);
    assert_eq!(p.duration(), 310);
}

#[test]
fn rolling_moves_the_edit_point_and_keeps_the_length() {
    let mut p = loaded();
    p.apply(EditCommand::AddEdit { at: SeqFrame(120) }).unwrap();
    let first = ids_on(&p, "V1")[0];
    p.apply(EditCommand::Roll { clip: first, delta: 30 }).unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 150, 1, 0), (150, 360, 1, 150)]);
    assert_eq!(lane(&p, "A1"), [(0, 150, 1, 0), (150, 360, 1, 150)]);
    assert_eq!(p.duration(), 360);
    let last = ids_on(&p, "V1")[1];
    assert_eq!(
        p.apply(EditCommand::Roll { clip: last, delta: 5 }),
        Err(EditError::NoClipAt(SeqFrame(360)))
    );
    // 뒤 클립(210프레임)을 다 먹으면 너무 짧아진다. 소스 끝을 넘어도 거부한다.
    assert_eq!(
        p.apply(EditCommand::Roll {
            clip: first,
            delta: 210
        }),
        Err(EditError::TooShort(last))
    );
    assert_eq!(
        p.apply(EditCommand::Roll {
            clip: first,
            delta: 300
        }),
        Err(EditError::OutOfSource(first))
    );
}

#[test]
fn slipping_changes_only_the_source_and_sliding_adjusts_the_neighbours() {
    let mut p = split_twice();
    let middle = ids_on(&p, "V1")[1];
    p.apply(EditCommand::Slip {
        clip: middle,
        delta: 10,
    })
    .unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 120, 1, 0), (120, 240, 1, 130), (240, 360, 1, 240)]);
    assert_eq!(lane(&p, "A1")[1], (120, 240, 1, 130));
    assert_eq!(
        p.apply(EditCommand::Slip {
            clip: middle,
            delta: 200
        }),
        Err(EditError::OutOfSource(middle))
    );

    let mut p = split_twice();
    let middle = ids_on(&p, "V1")[1];
    p.apply(EditCommand::Slide {
        clip: middle,
        delta: 20,
    })
    .unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 140, 1, 0), (140, 260, 1, 120), (260, 360, 1, 260)]);
    assert_eq!(lane(&p, "A1"), [(0, 140, 1, 0), (140, 260, 1, 120), (260, 360, 1, 260)]);
    assert_eq!(p.duration(), 360);
    let last = ids_on(&p, "V1")[2];
    assert_eq!(
        p.apply(EditCommand::Slide {
            clip: middle,
            delta: 100
        }),
        Err(EditError::TooShort(last))
    );
}

#[test]
fn unlinked_clips_are_edited_alone_and_can_be_linked_again() {
    let mut p = loaded();
    let (v, a) = (ids_on(&p, "V1")[0], ids_on(&p, "A1")[0]);
    p.select(Some(v));
    assert_eq!(p.selection(), [v, a]);
    // 연결을 풀면 선택도 풀려, 다음에 고르는 쪽만 따로 움직인다.
    p.apply(EditCommand::Unlink { clips: vec![v, a] }).unwrap();
    assert!(p.selection().is_empty());
    p.select(Some(v));
    assert_eq!(p.selection(), [v]);
    p.apply(EditCommand::Trim {
        clip: v,
        edge: Edge::Out,
        delta: -60,
        ripple: false,
        linked: true,
    })
    .unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 300, 1, 0)]);
    assert_eq!(lane(&p, "A1"), [(0, 360, 1, 0)]);
    p.apply(EditCommand::Link { clips: vec![v, a] }).unwrap();
    p.select(Some(a));
    assert_eq!(p.selection(), [v, a]);
}

#[test]
fn a_voice_over_take_is_imported_and_overwritten_onto_its_track_in_one_step() {
    let mut p = loaded();
    let applied = |p: &Project| p.history().iter().filter(|e| e.applied).count();
    let steps = applied(&p);
    // 1.5초(48kHz)는 45프레임: A1의 100프레임부터 덮어쓰고, 영상(V1)은 그대로다.
    let a1 = track(&p, "A1");
    let take = sound("보이스오버 1", 48_000, 72_000);
    p.apply(EditCommand::RecordVoiceOver {
        info: take.clone(),
        track: a1,
        at: SeqFrame(100),
    })
    .unwrap();
    let vo = asset(&p, 1);
    assert_eq!(p.assets().len(), 2);
    assert_eq!(
        lane(&p, "A1"),
        [(0, 100, 1, 0), (100, 145, vo.0, 0), (145, 360, 1, 145)]
    );
    assert_eq!(lane(&p, "V1"), [(0, 360, 1, 0)]);
    assert_eq!(p.selection(), [ids_on(&p, "A1")[1]]);
    // 가져오기와 놓기가 작업 내역 한 단계이고, 되돌리면 항목과 클립이 함께 사라진다.
    assert_eq!(applied(&p), steps + 1);
    assert_eq!(p.history().last().unwrap().label, "보이스오버 녹음");
    p.undo();
    assert_eq!(p.assets().len(), 1);
    assert_eq!(lane(&p, "A1"), [(0, 360, 1, 0)]);

    // 잠긴 트랙에는 놓지 않고 항목도 더하지 않는다. 한 프레임이 안 되는 소리도 놓지 않는다.
    set(&mut p, "A2", TrackChange::Lock(true));
    let a2 = track(&p, "A2");
    let refused = p.apply(EditCommand::RecordVoiceOver {
        info: take,
        track: a2,
        at: SeqFrame(0),
    });
    assert_eq!(refused, Err(EditError::TrackLocked(a2)));
    let short = p.apply(EditCommand::RecordVoiceOver {
        info: sound("보이스오버 2", 48_000, 1000),
        track: a1,
        at: SeqFrame(0),
    });
    assert_eq!(short, Err(EditError::EmptyRange));
    assert_eq!(p.assets().len(), 1);
}

#[test]
fn locked_tracks_refuse_edits() {
    let mut p = loaded();
    set(&mut p, "V1", TrackChange::Lock(true));
    let v = ids_on(&p, "V1")[0];
    let v1 = track(&p, "V1");
    assert_eq!(
        p.apply(EditCommand::Clear { clips: vec![v] }),
        Err(EditError::TrackLocked(v1))
    );
    // 잠긴 V1은 대상에서 빠지므로 편집점 추가는 A1만 자른다.
    p.apply(EditCommand::AddEdit { at: SeqFrame(100) }).unwrap();
    assert_eq!(lane(&p, "V1").len(), 1);
    assert_eq!(lane(&p, "A1").len(), 2);
}

#[test]
fn the_top_visible_video_track_wins() {
    let mut p = loaded();
    p.apply(EditCommand::Import(media("카페", 60, true))).unwrap();
    patch(&mut p, "V2", true);
    patch(&mut p, "A1", false);
    let cafe = asset(&p, 1);
    p.apply(EditCommand::Overwrite {
        asset: cafe,
        source_in: Tick(0),
        frames: 60,
        at: SeqFrame(100),
    })
    .unwrap();
    let plan = p.render_plan().unwrap();
    assert_eq!(plan.segments.len(), 3);
    assert_eq!(plan.to_source(SeqFrame(130)), Some((cafe, SrcFrame(30))));
    assert_eq!(plan.to_source(SeqFrame(160)), Some((AssetId(1), SrcFrame(160))));

    set(&mut p, "V2", TrackChange::Enable(false));
    let plan = p.render_plan().unwrap();
    assert_eq!(plan.segments.len(), 1, "a hidden track does not show");
    assert_eq!(plan.to_source(SeqFrame(130)), Some((AssetId(1), SrcFrame(130))));
}

#[test]
fn failed_commands_leave_everything_untouched_and_ids_stay_unique() {
    let mut p = split_twice();
    p.set_playhead(SeqFrame(77));
    let before = (
        p.sequence().cloned(),
        p.playhead(),
        p.history().len(),
        p.selection().to_vec(),
    );
    assert!(p.apply(EditCommand::AddEdit { at: SeqFrame(120) }).is_err());
    assert!(
        p.apply(EditCommand::RippleDelete {
            clips: vec![ClipId(999)]
        })
        .is_err()
    );
    assert!(p.apply(EditCommand::RippleDelete { clips: vec![] }).is_err());
    assert_eq!(
        (
            p.sequence().cloned(),
            p.playhead(),
            p.history().len(),
            p.selection().to_vec()
        ),
        before
    );
    p.apply(EditCommand::AddEdit { at: SeqFrame(60) }).unwrap();
    let mut ids: Vec<u64> = p.sequence().unwrap().clips().map(|c| c.id.0).collect();
    let count = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), count);
}

#[test]
fn undo_and_redo_walk_the_history() {
    let mut p = split_twice();
    let middle = ids_on(&p, "V1")[1];
    p.apply(EditCommand::RippleDelete { clips: vec![middle] }).unwrap();
    let labels = |p: &Project| p.history().iter().map(|h| (h.label, h.applied)).collect::<Vec<_>>();
    assert_eq!(
        labels(&p),
        [
            ("가져오기", true),
            ("편집점 추가", true),
            ("편집점 추가", true),
            ("리플 삭제", true)
        ]
    );
    assert_eq!(p.undo(), Some("리플 삭제"));
    assert_eq!(p.duration(), 360);
    assert_eq!(lane(&p, "V1").len(), 3);
    assert_eq!(p.undo(), Some("편집점 추가"));
    assert_eq!(lane(&p, "V1").len(), 2);
    assert_eq!(
        labels(&p),
        [
            ("가져오기", true),
            ("편집점 추가", true),
            ("편집점 추가", false),
            ("리플 삭제", false)
        ]
    );
    assert_eq!(p.redo(), Some("편집점 추가"));
    assert_eq!(lane(&p, "V1").len(), 3);

    // 되돌린 뒤 새로 편집하면 다시 실행할 단계는 사라진다.
    p.apply(EditCommand::AddEdit { at: SeqFrame(30) }).unwrap();
    assert!(!p.can_redo());
    assert_eq!(p.history().len(), 4);

    // 작업 내역의 처음으로 가면 빈 프로젝트다.
    p.go_to_history(0);
    assert!(p.sequence().is_none());
    assert_eq!(p.playhead(), SeqFrame(0));
    p.go_to_history(4);
    assert_eq!(lane(&p, "V1").len(), 4);
}

#[test]
fn saving_marks_the_state_and_undo_back_to_it_is_clean() {
    let mut p = loaded();
    assert!(p.is_dirty());
    p.mark_saved();
    assert!(!p.is_dirty());
    p.apply(EditCommand::AddEdit { at: SeqFrame(100) }).unwrap();
    assert!(p.is_dirty());
    p.undo();
    assert!(!p.is_dirty(), "undoing back to the saved state");
    p.redo();
    assert!(p.is_dirty());
}

#[test]
fn history_keeps_the_last_two_hundred_steps() {
    let mut p = loaded();
    for n in 0..(HISTORY_LIMIT + 5) {
        set(&mut p, "V3", TrackChange::Mute(n % 2 == 0));
    }
    assert_eq!(p.history().len(), HISTORY_LIMIT);
    while p.undo().is_some() {}
    assert!(
        p.sequence().is_some(),
        "the oldest steps were dropped, so the import stays"
    );
}

#[test]
fn project_files_round_trip_and_bad_files_are_refused() {
    let mut p = split_twice();
    p.apply(EditCommand::Import(media("카페", 60, true))).unwrap();
    set(&mut p, "A2", TrackChange::Solo(true));
    p.set_playhead(SeqFrame(77));
    let json = p.to_json();
    let mut q = Project::from_json(&json).unwrap();
    assert_eq!(q.sequence(), p.sequence());
    assert_eq!(q.assets(), p.assets());
    assert_eq!(q.playhead(), SeqFrame(77));
    assert!(!q.is_dirty());
    assert!(q.history().is_empty());
    assert_eq!(q.render_plan(), p.render_plan());

    // 읽은 프로젝트에서 새로 만든 ID는 겹치지 않는다.
    q.apply(EditCommand::AddEdit { at: SeqFrame(60) }).unwrap();
    let mut ids: Vec<u64> = q.sequence().unwrap().clips().map(|c| c.id.0).collect();
    let count = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), count);
    assert!(
        q.sequence()
            .unwrap()
            .clips()
            .all(|c| q.assets().iter().all(|a| a.id.0 != c.id.0))
    );

    assert_eq!(
        Project::from_json("not json").unwrap_err(),
        ProjectFileError::NotAProject
    );
    assert_eq!(
        Project::from_json("{\"format\":\"other\"}").unwrap_err(),
        ProjectFileError::NotAProject
    );
    let newer = json.replacen("\"version\": 2", "\"version\": 7", 1);
    assert_eq!(
        Project::from_json(&newer).unwrap_err(),
        ProjectFileError::NewerVersion(7)
    );
    let broken = json.replacen("\"frames\": 120", "\"frames\": 999", 1);
    assert!(
        matches!(Project::from_json(&broken), Err(ProjectFileError::Damaged(_))),
        "overlapping clips"
    );
}

#[test]
fn linking_media_is_one_undo_step_and_moves_every_item_of_that_file() {
    let mut p = loaded();
    p.mark_saved();
    let id = asset(&p, 0);
    p.apply(EditCommand::MakeSubclip {
        item: id,
        name: "부분".into(),
        subclip: katarina_core::Subclip {
            start: Tick(0),
            end: fps30().frame_to_tick(30),
            restrict_trims: false,
        },
    })
    .unwrap();
    let sub = p.assets().last().unwrap().id;
    let old = p.asset(id).unwrap().info.path.clone();
    // 원래 항목만 묻는다(하위 클립은 같은 파일이다).
    assert_eq!(p.refresh_missing(|_| false), [id]);
    assert!(p.is_missing(sub));
    let plan = p.render_plan().unwrap();
    assert!(
        plan.assets.iter().find(|a| a.id == id).unwrap().offline,
        "drawn as offline"
    );
    assert!(p.refresh_missing(|_| true).is_empty());
    assert!(!p.render_plan().unwrap().assets.iter().any(|a| a.offline));
    let mut moved = media("해변", 360, true);
    moved.path = PathBuf::from("/새 폴더/해변.mp4");
    let before = p.revision();
    p.apply(EditCommand::LinkMedia {
        links: vec![(id, moved.clone())],
    })
    .unwrap();
    assert_eq!(p.asset(id).unwrap().info.path, moved.path);
    assert_eq!(
        p.asset(sub).unwrap().info.path,
        moved.path,
        "the subclip follows its file"
    );
    assert!(p.asset(sub).unwrap().subclip.is_some());
    assert_ne!(p.revision(), before);
    assert_eq!(p.undo(), Some("미디어 연결"));
    assert_eq!(p.asset(id).unwrap().info.path, old);
    assert_eq!(p.asset(sub).unwrap().info.path, old);
    p.redo();
    assert_eq!(
        p.apply(EditCommand::LinkMedia {
            links: vec![(id, moved)]
        }),
        Err(EditError::Unchanged)
    );
    assert!(matches!(
        p.apply(EditCommand::LinkMedia {
            links: vec![(AssetId(99), media("x", 1, false))]
        }),
        Err(EditError::UnknownAsset(_))
    ));
    // 시퀀스가 쓰는 구간의 끝(클립이 놓인 120프레임).
    assert_eq!(p.media_used_until(sub), p.media_used_until(id));
    assert!(p.media_used_until(id).is_some());
}

#[test]
fn media_made_offline_is_not_asked_for_and_linking_brings_it_back() {
    let mut p = loaded();
    let id = asset(&p, 0);
    p.apply(EditCommand::MakeOffline { items: vec![id] }).unwrap();
    assert!(p.asset(id).unwrap().offline);
    assert_eq!(p.offline_media(), [id]);
    assert!(
        p.refresh_missing(|_| false).is_empty(),
        "offline on purpose is not missing"
    );
    assert!(p.render_plan().unwrap().assets.iter().any(|a| a.id == id && a.offline));
    assert_eq!(
        p.apply(EditCommand::MakeOffline { items: vec![id] }),
        Err(EditError::Unchanged)
    );
    assert_eq!(
        p.apply(EditCommand::MakeOffline {
            items: vec![AssetId(99)]
        }),
        Err(EditError::NothingSelected)
    );
    let info = p.asset(id).unwrap().info.clone();
    p.apply(EditCommand::LinkMedia {
        links: vec![(id, info)],
    })
    .unwrap();
    assert!(!p.asset(id).unwrap().offline);
    assert!(p.offline_media().is_empty());
    p.undo();
    assert!(p.asset(id).unwrap().offline);
}

#[test]
fn link_candidates_are_checked_against_the_original_file() {
    use katarina_core::relink::{MatchOptions, check, identity_of};
    let dir = std::env::temp_dir().join(format!("katarina-relink-check-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let same = dir.join("해변.mp4");
    let other = dir.join("다른.mp4");
    std::fs::write(&same, vec![7u8; 3 << 20]).unwrap();
    std::fs::write(&other, vec![8u8; 1000]).unwrap();
    let mut old = media("해변", 360, true);
    old.identity = Some(identity_of(&same).unwrap());
    let probe = |info: MediaInfo| {
        move |path: &std::path::Path| {
            Ok(MediaInfo {
                path: path.into(),
                ..info
            })
        }
    };
    let options = MatchOptions::default();

    let found = check(&old, None, &same, &options, probe(old.clone()));
    assert!(found.ok, "{:?}", found.problems);
    assert_eq!(found.same_file, Some(true));
    assert_eq!(found.info.unwrap().identity, old.identity);

    // 이름도 내용도 다르면 열어 보지도 않는다.
    let refused = check(&old, None, &other, &options, |_| panic!("not opened"));
    assert!(!refused.ok);
    assert_eq!(refused.same_file, Some(false));
    assert_eq!(refused.problems.len(), 2, "{:?}", refused.problems);
    assert!(refused.score < found.score);

    // 지문을 보지 않으면 다른 내용도 열어 보고, 스트림 정보로 견준다.
    let loose = MatchOptions {
        file_name: false,
        clip_id: false,
        ..options
    };
    let mut other_rate = old.clone();
    other_rate.frame_rate = FrameRate::new(25, 1).unwrap();
    other_rate.frame_count = 300;
    let refused = check(&old, None, &other, &loose, probe(other_rate));
    assert_eq!(refused.problems.len(), 1, "only the frame rate: {:?}", refused.problems);
    assert!(refused.problems[0].starts_with("영상이 다릅니다"));
    // 시퀀스가 쓰는 구간보다 짧으면 언제나 거절한다.
    let no_duration = MatchOptions {
        duration: false,
        ..loose
    };
    let short = check(
        &old,
        Some(fps30().frame_to_tick(200)),
        &other,
        &no_duration,
        probe(media("다른", 100, true)),
    );
    assert_eq!(short.problems, ["시퀀스에서 쓰는 구간보다 짧습니다"]);
    // 사진은 동영상을 바꿔 넣을 수 없다.
    let photo = check(&old, None, &other, &loose, probe(still("다른", 1280, 720)));
    assert!(photo.problems[0].starts_with("종류가 다릅니다"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_render_plan_is_a_snapshot() {
    let mut p = split_twice();
    let plan = p.render_plan().unwrap();
    let middle = ids_on(&p, "V1")[1];
    p.apply(EditCommand::RippleDelete { clips: vec![middle] }).unwrap();
    assert_eq!(plan.total_frames, 360);
    assert_eq!(plan.segments.len(), 1, "cuts without deletions keep one segment");
    assert_eq!(plan.sample_rate, 48_000);
    assert!(plan.has_audio());

    let plan = p.render_plan().unwrap();
    assert_eq!(plan.tail_from(SeqFrame(0)), plan.segments);
    let tail = plan.tail_from(SeqFrame(100));
    assert_eq!(
        (tail[0].seq_start, tail[0].src_in, tail[0].src_out),
        (SeqFrame(100), SrcFrame(100), SrcFrame(120))
    );
    let tail = plan.tail_from(SeqFrame(130));
    assert_eq!((tail[0].seq_start, tail[0].src_in), (SeqFrame(130), SrcFrame(250)));
    assert!(plan.tail_from(SeqFrame(240)).is_empty());
}

#[test]
fn the_playhead_is_clamped_and_selection_ignores_unknown_clips() {
    let mut p = loaded();
    p.set_playhead(SeqFrame(-5));
    assert_eq!(p.playhead(), SeqFrame(0));
    p.set_playhead(SeqFrame(9999));
    assert_eq!(p.playhead(), SeqFrame(360));
    p.select(Some(ClipId(999)));
    assert!(p.selection().is_empty());
    let empty = Project::new();
    assert_eq!(empty.duration(), 0);
    assert!(!empty.can_add_edit() && !empty.can_delete() && !empty.can_export());
    assert_eq!(empty.render_plan(), Err(RenderError::Empty));
}

#[test]
fn a_still_starts_a_sequence_at_its_size_and_lasts_as_long_as_needed() {
    let mut p = Project::new();
    // 홀수 크기 사진: 시퀀스는 짝수로 내린 크기, 29.97fps.
    p.apply(EditCommand::Import(still("노을", 1001, 667))).unwrap();
    let seq = p.sequence().unwrap();
    let out = seq.output();
    assert_eq!((out.width, out.height), (1000, 666));
    assert_eq!(out.frame_rate, FrameRate::new(30_000, 1001).unwrap());
    // 기본 5초(150프레임)를 V1에만 놓는다.
    let photo = asset(&p, 0);
    assert_eq!(lane(&p, "V1"), [(0, 150, photo.0, 0)]);
    assert!(lane(&p, "A1").is_empty());
    assert_eq!(STILL_DEFAULT_SECONDS, 5);
    assert_eq!(p.assets()[0].info.placement_frames(fps30()), 150);

    // 원하는 만큼 길게 놓을 수 있다(10분).
    p.apply(EditCommand::Overwrite {
        asset: photo,
        source_in: Tick(0),
        frames: 17_982,
        at: SeqFrame(150),
    })
    .unwrap();
    assert_eq!(p.duration(), 150 + 17_982);
    let plan = p.render_plan().unwrap();
    assert!(!plan.has_audio(), "a still has no sound");
}

#[test]
fn a_sound_file_goes_on_audio_tracks_only() {
    // 소리 파일로 시작하면 FilmCraft의 기본 시퀀스(1920×1080, 23.976fps)에 그 샘플 레이트.
    let mut p = Project::new();
    p.apply(EditCommand::Import(sound("배경음", 44_100, 110_250))).unwrap();
    let seq = p.sequence().unwrap();
    let out = seq.output();
    assert_eq!((out.width, out.height), (1920, 1080));
    assert_eq!(out.frame_rate, FrameRate::new(24_000, 1001).unwrap());
    assert_eq!(seq.sample_rate(), 44_100);
    // 2.5초 = 23.976fps의 59프레임(다 들어가는 프레임만).
    assert!(lane(&p, "V1").is_empty());
    assert_eq!(lane(&p, "A1"), [(0, 59, asset(&p, 0).0, 0)]);
    let plan = p.render_plan().unwrap();
    assert!(plan.segments.iter().all(|s| s.is_gap()), "nothing to see");
    assert!(plan.has_audio());

    // 영상 시퀀스에 넣으면 A1에만 놓이고 연결할 영상이 없다.
    let mut p = loaded();
    p.apply(EditCommand::Import(sound("배경음", 48_000, 96_000))).unwrap();
    let music = asset(&p, 1);
    p.apply(EditCommand::Overwrite {
        asset: music,
        source_in: Tick(0),
        frames: 60,
        at: SeqFrame(360),
    })
    .unwrap();
    let movie = asset(&p, 0).0;
    assert_eq!(lane(&p, "V1"), [(0, 360, movie, 0)]);
    assert_eq!(lane(&p, "A1"), [(0, 360, movie, 0), (360, 420, music.0, 0)]);
    let placed = ids_on(&p, "A1")[1];
    assert_eq!(p.sequence().unwrap().linked(placed), [placed]);
    // 파일보다 길게는 놓지 않는다(2초 = 60프레임).
    assert_eq!(
        p.apply(EditCommand::Overwrite {
            asset: music,
            source_in: Tick(0),
            frames: 61,
            at: SeqFrame(0),
        }),
        Err(EditError::SourceRange(music))
    );
    // 오디오 패치가 없으면 놓을 곳이 없다.
    patch(&mut p, "A1", false);
    assert_eq!(
        p.apply(EditCommand::Overwrite {
            asset: music,
            source_in: Tick(0),
            frames: 30,
            at: SeqFrame(0),
        }),
        Err(EditError::NoSourcePatch)
    );
}

#[test]
fn marks_are_undoable_saved_and_cleared_by_extract() {
    let mut p = loaded();
    let a = asset(&p, 0);
    let seq_marks = Marks {
        mark_in: Some(SeqFrame(60)),
        mark_out: Some(SeqFrame(119)),
    };
    p.apply(EditCommand::SequenceMarks(seq_marks)).unwrap();
    assert_eq!(p.sequence_marks(), seq_marks);
    assert_eq!(p.sequence().unwrap().marked_range(), (SeqFrame(60), SeqFrame(120)));
    let source = Marks {
        mark_in: Some(ticks(30)),
        mark_out: None,
    };
    p.apply(EditCommand::SourceMarks {
        asset: a,
        marks: source,
    })
    .unwrap();
    assert_eq!(p.source_marks(a), source);
    assert_eq!(p.history().last().unwrap().label, "표시");

    // 저장하고 다시 열어도 그대로다.
    let q = Project::from_json(&p.to_json()).unwrap();
    assert_eq!((q.sequence_marks(), q.source_marks(a)), (seq_marks, source));

    // 되돌리면 표시도 돌아간다.
    p.undo();
    assert!(p.source_marks(a).is_empty());

    // 구간 삭제(간격 닫기)는 표시를 지우고 재생 헤드를 구간 시작으로 옮긴다.
    p.set_playhead(SeqFrame(300));
    p.apply(EditCommand::Extract {
        start: SeqFrame(60),
        end: SeqFrame(120),
    })
    .unwrap();
    assert!(p.sequence_marks().is_empty());
    assert_eq!(p.playhead(), SeqFrame(60));
    assert_eq!(p.duration(), 300);
}

#[test]
fn inserted_clips_are_selected_and_a_source_plan_covers_the_whole_asset() {
    let mut p = loaded();
    p.apply(EditCommand::Import(media("카페", 60, true))).unwrap();
    let cafe = asset(&p, 1);
    p.apply(EditCommand::Insert {
        asset: cafe,
        source_in: Tick(0),
        frames: 60,
        at: SeqFrame(100),
    })
    .unwrap();
    let placed: Vec<_> = p.selection().to_vec();
    assert_eq!(placed.len(), 2, "the new video and sound are selected");
    assert!(
        placed
            .iter()
            .all(|c| p.sequence().unwrap().clip(*c).unwrap().1.asset == cafe)
    );
    assert_eq!(p.playhead(), SeqFrame(160));

    let plan = katarina_core::RenderPlan::source(&p.assets()[1], fps30());
    assert_eq!((plan.total_frames, plan.output.frame_rate), (60, fps30()));
    assert_eq!(plan.to_source(SeqFrame(59)), Some((cafe, SrcFrame(59))));
    assert!(plan.has_audio());
}

#[test]
fn a_clicked_gap_is_selected_and_closes_with_ripple_delete() {
    let mut p = split_twice();
    let middle = ids_on(&p, "V1")[1];
    p.apply(EditCommand::Clear { clips: vec![middle] }).unwrap();
    let v1 = track(&p, "V1");
    // 두 클립 사이를 누르면 그 빈 구간이 골라지고, 클립 위나 마지막 클립 뒤는 빈 구간이 아니다.
    let first = ids_on(&p, "V1")[0];
    p.select(Some(first));
    assert!(p.select_gap(v1, SeqFrame(150)));
    assert_eq!(
        p.gap(),
        Some(Gap {
            track: v1,
            start: SeqFrame(120),
            end: SeqFrame(240)
        })
    );
    assert!(p.selection().is_empty(), "고른 클립은 풀린다");
    assert!(!p.select_gap(v1, SeqFrame(300)));
    assert!(!p.select_gap(v1, SeqFrame(400)));
    assert_eq!(p.gap(), None);
    // 클립을 고르면 빈 구간은 풀린다.
    p.select_gap(v1, SeqFrame(150));
    p.set_selection(vec![first]);
    assert_eq!(p.gap(), None);

    // 닫으면 그 트랙과 동기화 잠금된 트랙의 뒤가 당겨지고, 재생 헤드는 같은 내용을 따라간다.
    p.select_gap(v1, SeqFrame(150));
    assert!(p.can_close_gap());
    p.set_playhead(SeqFrame(300));
    p.apply(EditCommand::CloseGap {
        track: v1,
        at: SeqFrame(150),
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "리플 삭제");
    assert_eq!(lane(&p, "V1"), [(0, 120, 1, 0), (120, 240, 1, 240)]);
    assert_eq!(lane(&p, "A1"), [(0, 120, 1, 0), (120, 240, 1, 240)]);
    assert_eq!(p.playhead(), SeqFrame(180));
    assert_eq!(p.gap(), None, "닫은 빈 구간은 더 고른 상태가 아니다");
    assert_eq!(
        p.apply(EditCommand::CloseGap {
            track: v1,
            at: SeqFrame(150)
        }),
        Err(EditError::NoGap)
    );
    p.undo();
    assert_eq!(lane(&p, "V1"), [(0, 120, 1, 0), (240, 360, 1, 240)]);
}

#[test]
fn a_gap_does_not_close_past_a_sync_locked_clip_or_on_a_locked_track() {
    let mut p = split_twice();
    let middle = ids_on(&p, "V1")[1];
    p.apply(EditCommand::Unlink { clips: vec![middle] }).unwrap();
    p.apply(EditCommand::Clear { clips: vec![middle] }).unwrap();
    let (v1, a1) = (track(&p, "V1"), track(&p, "A1"));
    // A1의 클립이 그 구간에 있어 당길 수 없다.
    assert!(p.select_gap(v1, SeqFrame(150)));
    assert!(!p.can_close_gap());
    let close = EditCommand::CloseGap {
        track: v1,
        at: SeqFrame(150),
    };
    assert_eq!(p.apply(close.clone()), Err(EditError::Blocked(a1)));
    // 시퀀스 전체로는 빈 구간이 아니다.
    assert_eq!(p.apply(EditCommand::CloseGaps), Err(EditError::NoGap));
    // A1의 동기화 잠금을 끄면 V1만 당겨진다.
    p.apply(EditCommand::Track {
        track: a1,
        change: TrackChange::SyncLock(false),
    })
    .unwrap();
    p.apply(close.clone()).unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 120, 1, 0), (120, 240, 1, 240)]);
    assert_eq!(lane(&p, "A1"), [(0, 120, 1, 0), (120, 240, 1, 120), (240, 360, 1, 240)]);
    p.undo();
    // 잠긴 트랙의 빈 구간은 고를 수도 닫을 수도 없다.
    p.apply(EditCommand::Track {
        track: v1,
        change: TrackChange::Lock(true),
    })
    .unwrap();
    assert!(!p.select_gap(v1, SeqFrame(150)));
    assert_eq!(p.apply(close), Err(EditError::TrackLocked(v1)));
}

#[test]
fn close_gap_closes_every_empty_stretch_between_in_and_out() {
    let mut p = loaded();
    for at in [60, 120, 240, 300] {
        p.apply(EditCommand::AddEdit { at: SeqFrame(at) }).unwrap();
    }
    let v1 = ids_on(&p, "V1");
    p.apply(EditCommand::Clear {
        clips: vec![v1[1], v1[3]],
    })
    .unwrap();
    p.apply(EditCommand::CloseGaps).unwrap();
    assert_eq!(p.history().last().unwrap().label, "빈 구간 제거");
    let closed = [(0, 60, 1, 0), (60, 180, 1, 120), (180, 240, 1, 300)];
    assert_eq!(lane(&p, "V1"), closed);
    assert_eq!(lane(&p, "A1"), closed);
    assert_eq!(p.apply(EditCommand::CloseGaps), Err(EditError::NoGap));
    p.undo();
    // 시작 표시 뒤의 빈 구간만 닫는다.
    p.apply(EditCommand::SequenceMarks(Marks {
        mark_in: Some(SeqFrame(200)),
        mark_out: None,
    }))
    .unwrap();
    p.apply(EditCommand::CloseGaps).unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 60, 1, 0), (120, 240, 1, 120), (240, 300, 1, 300)]);
    p.undo();
    // 그 뒤에 클립이 있는 트랙이 잠겨 있으면 거부한다.
    let a1 = track(&p, "A1");
    p.apply(EditCommand::Track {
        track: a1,
        change: TrackChange::Lock(true),
    })
    .unwrap();
    p.apply(EditCommand::SequenceMarks(Marks::default())).unwrap();
    assert_eq!(p.apply(EditCommand::CloseGaps), Err(EditError::TrackLocked(a1)));
}

#[test]
fn tracks_are_added_where_asked_and_named_by_their_place() {
    let mut p = loaded();
    let names = |p: &Project| -> Vec<String> { p.sequence().unwrap().tracks().map(|t| t.name.clone()).collect() };
    let (old_v2, old_a1) = (track(&p, "V2"), track(&p, "A1"));
    assert_eq!(
        p.apply(EditCommand::AddTracks {
            video: 0,
            video_after: 0,
            audio: 0,
            audio_after: 0,
            audio_channels: TrackChannels::Stereo,
        }),
        Err(EditError::NoTracks)
    );
    // V1 뒤에 비디오 둘, 맨 앞에 오디오 하나.
    p.apply(EditCommand::AddTracks {
        video: 2,
        video_after: 1,
        audio: 1,
        audio_after: 0,
        audio_channels: TrackChannels::Stereo,
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "트랙 추가");
    assert_eq!(names(&p), ["V1", "V2", "V3", "V4", "V5", "A1", "A2", "A3", "A4"]);
    assert_eq!(track(&p, "V4"), old_v2);
    assert_eq!(track(&p, "A2"), old_a1);
    assert_eq!(lane(&p, "A2"), [(0, 360, 1, 0)], "클립은 원래 트랙에 남는다");
    assert_eq!(p.sequence().unwrap().patched_tracks().1, Some(old_a1));
    // 새 트랙의 대상을 끄고 되돌려도 된다(그 트랙이 없던 기록은 건너뛴다).
    let new = track(&p, "V2");
    p.apply(EditCommand::Track {
        track: new,
        change: TrackChange::Target(false),
    })
    .unwrap();
    assert!(!p.sequence().unwrap().track(new).unwrap().targeted);
    p.undo();
    assert_eq!(names(&p), ["V1", "V2", "V3", "A1", "A2", "A3"]);
    p.redo();
    assert!(!p.sequence().unwrap().track(new).unwrap().targeted);
}

#[test]
fn deleting_tracks_takes_their_clips_and_keeps_one_track_of_each_kind() {
    let mut p = loaded();
    let names = |p: &Project| -> Vec<String> { p.sequence().unwrap().tracks().map(|t| t.name.clone()).collect() };
    let (v1, v2, v3) = (track(&p, "V1"), track(&p, "V2"), track(&p, "V3"));
    let a1 = track(&p, "A1");
    p.select(Some(ids_on(&p, "V1")[0]));
    // 소스가 패치된 V1을 지우면 클립도 사라지고, 남은 첫 트랙(옛 V2)이 V1이 되어 패치된다.
    p.apply(EditCommand::DeleteTracks { tracks: vec![v1] }).unwrap();
    assert_eq!(p.history().last().unwrap().label, "트랙 삭제");
    assert_eq!(names(&p), ["V1", "V2", "A1", "A2", "A3"]);
    assert_eq!(track(&p, "V1"), v2);
    assert_eq!(p.sequence().unwrap().patched_tracks().0, Some(v2));
    assert_eq!(p.selection(), [ids_on(&p, "A1")[0]], "지운 클립은 선택에서 빠진다");
    assert_eq!(lane(&p, "A1"), [(0, 360, 1, 0)]);
    p.undo();
    assert_eq!(names(&p), ["V1", "V2", "V3", "A1", "A2", "A3"]);
    // 모두 고르면 첫 트랙은 남긴다. 하나뿐이면 지울 것이 없다.
    p.apply(EditCommand::DeleteTracks {
        tracks: vec![v1, v2, v3],
    })
    .unwrap();
    assert_eq!(names(&p), ["V1", "A1", "A2", "A3"]);
    assert_eq!(track(&p, "V1"), v1);
    assert_eq!(
        p.apply(EditCommand::DeleteTracks { tracks: vec![v1] }),
        Err(EditError::NoTracks)
    );
    assert_eq!(
        p.apply(EditCommand::DeleteTracks { tracks: vec![v2, a1] }),
        Err(EditError::NoSuchTrack)
    );
}

/// 트랙의 전환: (시작, 끝, 컷, 나가는 클립이 있는지, 들어오는 클립이 있는지).
fn fades_on(p: &Project, name: &str) -> Vec<(i64, i64, i64, bool, bool)> {
    let seq = p.sequence().unwrap();
    let t = seq.tracks().find(|t| t.name == name).unwrap();
    t.transitions()
        .iter()
        .map(|x| {
            let (s, e, cut) = t.transition_span(x).unwrap();
            (s.0, e.0, cut.0, x.from.is_some(), x.to.is_some())
        })
        .collect()
}

#[test]
fn a_transition_goes_on_the_edit_point_at_the_playhead() {
    let mut p = split_twice();
    // 두 클립 사이에는 컷의 가운데에 30프레임(영상), 한쪽뿐이면 그 끝에서 1초(소리).
    p.apply(EditCommand::ApplyTransition {
        kind: TransitionKind::CrossDissolve,
        at: SeqFrame(121),
        clips: Vec::new(),
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "비디오 전환 적용");
    assert_eq!(fades_on(&p, "V1"), [(105, 135, 120, true, true)]);
    assert!(fades_on(&p, "A1").is_empty(), "영상 전환은 소리에 걸리지 않는다");
    let v1 = track(&p, "V1");
    let kind = p.sequence().unwrap().track(v1).unwrap().transitions()[0].kind;
    assert_eq!(kind, TransitionKind::CrossDissolve, "FilmCraft의 기본 영상 전환");
    p.apply(EditCommand::ApplyTransition {
        kind: TransitionKind::ConstantPower,
        at: SeqFrame(0),
        clips: Vec::new(),
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "오디오 전환 적용");
    assert_eq!(fades_on(&p, "A1"), [(0, 30, 0, false, true)]);
    // 편집점에서 3프레임 이상 떨어져 있으면 놓을 곳이 없다.
    assert_eq!(
        p.apply(EditCommand::ApplyTransition {
            kind: TransitionKind::CrossDissolve,
            at: SeqFrame(60),
            clips: Vec::new(),
        }),
        Err(EditError::NoEditPoint)
    );
    // 대상이 아니거나 잠긴 트랙에는 놓지 않는다.
    p.apply(EditCommand::Track {
        track: v1,
        change: TrackChange::Lock(true),
    })
    .unwrap();
    assert_eq!(
        p.apply(EditCommand::ApplyTransition {
            kind: TransitionKind::CrossDissolve,
            at: SeqFrame(240),
            clips: Vec::new(),
        }),
        Err(EditError::TrackLocked(v1))
    );
}

#[test]
fn selected_clips_get_transitions_on_both_ends_and_they_are_cleared_like_clips() {
    let mut p = split_twice();
    let middle = ids_on(&p, "V1")[1];
    let apply = EditCommand::ApplyTransition {
        kind: TransitionKind::CrossDissolve,
        at: SeqFrame(0),
        clips: vec![middle],
    };
    p.apply(apply.clone()).unwrap();
    assert_eq!(
        fades_on(&p, "V1"),
        [(105, 135, 120, true, true), (225, 255, 240, true, true)]
    );
    // 이미 전환이 있는 컷은 그대로 둔다.
    assert_eq!(p.apply(apply), Err(EditError::NoEditPoint));
    // 전환을 고르면 고른 클립은 풀리고, 지우면 사라진다.
    let seq = p.sequence().unwrap();
    let first = seq.video_tracks()[0].transitions()[0].id;
    p.select(Some(middle));
    p.select_transition(first, false);
    assert!(p.selection().is_empty());
    assert_eq!(p.selected_transitions(), [first]);
    p.apply(EditCommand::RemoveTransitions {
        transitions: vec![first],
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "지우기");
    assert_eq!(fades_on(&p, "V1"), [(225, 255, 240, true, true)]);
    assert!(p.selected_transitions().is_empty());
    p.undo();
    assert_eq!(fades_on(&p, "V1").len(), 2);
    // 저장했다 열어도 남는다.
    let reopened = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(fades_on(&reopened, "V1").len(), 2);
}

#[test]
fn transitions_follow_their_clips() {
    let mut p = split_twice();
    let clips = ids_on(&p, "V1");
    p.apply(EditCommand::ApplyTransition {
        kind: TransitionKind::CrossDissolve,
        at: SeqFrame(0),
        clips: vec![clips[1]],
    })
    .unwrap();
    // 클립을 나누면 끝의 전환은 오른쪽 조각을 따라간다.
    p.apply(EditCommand::Razor {
        clip: clips[1],
        at: SeqFrame(180),
    })
    .unwrap();
    assert_eq!(
        fades_on(&p, "V1"),
        [(105, 135, 120, true, true), (225, 255, 240, true, true)]
    );
    // 앞 클립을 리플 삭제하면 그 클립에 걸린 전환은 사라지고 남은 전환은 함께 당겨진다.
    p.apply(EditCommand::RippleDelete { clips: vec![clips[0]] }).unwrap();
    assert_eq!(fades_on(&p, "V1"), [(105, 135, 120, true, true)]);
    // 클립이 짧아지면 전환도 그 안으로 줄어든다.
    let last = ids_on(&p, "V1")[2];
    p.apply(EditCommand::Trim {
        clip: last,
        edge: Edge::Out,
        delta: -110,
        ripple: false,
        linked: true,
    })
    .unwrap();
    assert_eq!(fades_on(&p, "V1"), [(105, 130, 120, true, true)]);
}

#[test]
fn the_render_plan_mixes_two_clips_and_fades_a_single_one() {
    let mut p = split_twice();
    for kind in [TransitionKind::CrossDissolve, TransitionKind::ConstantPower] {
        for at in [0, 120] {
            p.apply(EditCommand::ApplyTransition {
                kind,
                at: SeqFrame(at),
                clips: Vec::new(),
            })
            .unwrap();
        }
    }
    let plan = p.render_plan().unwrap();
    let source = asset(&p, 0);
    let fade = |out: bool, start: i64, frames: i64| {
        Some(Fade {
            out,
            start: SrcFrame(start),
            frames,
            black: false,
            curve: Default::default(),
        })
    };
    // 처음은 검정에서 나타나고, 컷에서는 두 클립을 30프레임 동안 섞는다(들어오는 클립은 시작
    // 앞 15프레임을 원본에서 이어 읽는다).
    let mixed = Mix {
        asset: source,
        from: SrcFrame(105),
        to: SrcFrame(105),
        frames: 30,
        incoming: Default::default(),
        incoming_animation: None,
        incoming_timing: None,
        incoming_fx: None,
        curve: Default::default(),
    };
    let mix = Some(mixed);
    type Shape = (i64, i64, i64, Option<Fade>, Option<Mix>);
    let shape = |lane: &[katarina_core::Segment]| -> Vec<Shape> {
        lane.iter()
            .map(|s| (s.seq_start.0, s.seq_end().0, s.src_in.0, s.fade, s.mix))
            .collect()
    };
    let video = shape(&plan.segments);
    assert_eq!(
        video,
        [
            (0, 30, 0, fade(false, 0, 30), None),
            (30, 105, 30, None, None),
            (105, 135, 105, None, mix),
            (135, 360, 135, None, None)
        ]
    );
    // 소리는 1초 크로스페이드.
    assert_eq!(shape(&plan.audio[0].segments), video);
    // 전환 중간에서 자른 구간도 같은 섞기를 가리킨다.
    let tail = plan.tail_from(SeqFrame(110));
    assert_eq!((tail[0].src_in, tail[0].mix), (SrcFrame(110), mix));
    assert_eq!(mixed.offset(&tail[0]), 5);
    assert_eq!(plan.frame_at(SeqFrame(125)).unwrap().mix, mix);

    // 검정으로 물들이기로 바꾸면 섞지 않고 컷 앞뒤로 어두워졌다 밝아진다.
    let cut = p.sequence().unwrap().video_tracks()[0].transitions()[1].id;
    p.apply(EditCommand::SetTransitionKind {
        transitions: vec![cut],
        kind: TransitionKind::DipToBlack,
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "검정으로 물들이기 적용");
    let plan = p.render_plan().unwrap();
    // 검정을 거치는 페이드다(위 트랙이어도 아래 트랙이 비치지 않는다).
    let dip = |out, start| {
        Some(Fade {
            black: true,
            ..fade(out, start, 15).unwrap()
        })
    };
    assert_eq!(
        shape(&plan.segments)[2..4],
        [
            (105, 120, 105, dip(true, 105), None),
            (120, 135, 120, dip(false, 120), None)
        ]
    );
    // 소리 전환은 영상 전환으로 바꿀 수 없다.
    let sound = p.sequence().unwrap().audio_tracks()[0].transitions()[0].id;
    assert_eq!(
        p.apply(EditCommand::SetTransitionKind {
            transitions: vec![sound],
            kind: TransitionKind::DipToBlack,
        }),
        Err(EditError::NoTransition)
    );
}

#[test]
fn a_clip_dragged_over_its_neighbour_crossfades_over_the_overlap() {
    let mut p = loaded();
    p.apply(EditCommand::AddEdit { at: SeqFrame(180) }).unwrap();
    let second = ids_on(&p, "V1")[1];
    let both = p.sequence().unwrap().linked(second);
    // 뒤 클립을 30프레임 앞으로 끌어 겹친다. 경계는 겹친 구간 가운데(165)로 가고, 앞 클립은 끝을,
    // 뒤 클립은 시작을 원본에서 되살려 둘 다 내용이 잘리지 않는다.
    p.apply(EditCommand::Move {
        clips: both,
        delta: -30,
        video_tracks: 0,
        audio_tracks: 0,
        insert: false,
        copy: false,
    })
    .unwrap();
    assert_eq!(lane(&p, "V1"), [(0, 165, 1, 0), (165, 330, 1, 195)]);
    assert_eq!(lane(&p, "A1"), [(0, 165, 1, 0), (165, 330, 1, 195)]);
    assert_eq!(fades_on(&p, "V1"), [(150, 180, 165, true, true)]);
    assert_eq!(fades_on(&p, "A1"), [(150, 180, 165, true, true)]);
    let seq = p.sequence().unwrap();
    assert_eq!(
        seq.video_tracks()[0].transitions()[0].kind,
        TransitionKind::CrossDissolve
    );
    assert_eq!(
        seq.audio_tracks()[0].transitions()[0].kind,
        TransitionKind::ConstantPower
    );
    // 겹친 동안 앞 클립은 150–180(원래 꼬리)을, 뒤 클립은 180부터(원래 머리) 보인다.
    let plan = p.render_plan().unwrap();
    let mixed = plan.segments.iter().find(|s| s.mix.is_some()).unwrap();
    assert_eq!((mixed.seq_start.0, mixed.src_in.0, mixed.src_out.0), (150, 150, 180));
    assert_eq!(mixed.mix.unwrap().to, SrcFrame(180));
    p.undo();
    assert!(fades_on(&p, "V1").is_empty());

    // 앞 클립을 뒤 클립 위로 끌어도(꼬리가 겹침) 섞인다.
    let first = ids_on(&p, "V1")[0];
    let both = p.sequence().unwrap().linked(first);
    p.apply(EditCommand::Move {
        clips: both,
        delta: 20,
        video_tracks: 0,
        audio_tracks: 0,
        insert: false,
        copy: false,
    })
    .unwrap();
    assert_eq!(lane(&p, "V1"), [(20, 190, 1, 0), (190, 360, 1, 190)]);
    assert_eq!(fades_on(&p, "V1"), [(180, 200, 190, true, true)]);
    p.undo();

    // 맞닿게 놓거나 한 클립 안에 통째로 놓으면 전환 없이 덮어쓴다.
    p.apply(EditCommand::Import(media("짧은", 30, true))).unwrap();
    let short = asset(&p, 1);
    let v1 = track(&p, "V1");
    let a1 = track(&p, "A1");
    let place = |at: i64| EditCommand::Place {
        asset: short,
        source_in: Tick(0),
        frames: 30,
        at: SeqFrame(at),
        video: Some(PlaceTrack::Track(v1)),
        audio: Some(PlaceTrack::Track(a1)),
        insert: false,
    };
    p.apply(place(360)).unwrap();
    p.apply(place(60)).unwrap();
    assert!(fades_on(&p, "V1").is_empty());
    p.undo();
    p.undo();
    // 끌어 놓은 원본이 앞 클립 끝에 10프레임 겹치면 그 10프레임이 섞인다.
    p.apply(place(350)).unwrap();
    assert_eq!(lane(&p, "V1")[1..], [(180, 355, 1, 180), (355, 380, short.0, 5)]);
    assert_eq!(fades_on(&p, "V1"), [(350, 360, 355, true, true)]);
    // 삽입(⌘)으로 놓으면 겹침이 아니다.
    p.undo();
    p.apply(EditCommand::Place {
        asset: short,
        source_in: Tick(0),
        frames: 30,
        at: SeqFrame(350),
        video: Some(PlaceTrack::Track(v1)),
        audio: Some(PlaceTrack::Track(a1)),
        insert: true,
    })
    .unwrap();
    assert!(fades_on(&p, "V1").is_empty());
}

#[test]
fn a_transition_dropped_on_a_clip_edge_is_aligned_and_can_be_resized() {
    let mut p = split_twice();
    let clips = ids_on(&p, "V1");
    let drop = |p: &mut Project, kind, clip, edge, align| {
        p.apply(EditCommand::PlaceTransition {
            kind,
            clip,
            edge,
            align,
        })
    };
    // 첫 클립의 시작(앞에 클립 없음)은 정렬과 상관없이 클립 시작에서 시작한다.
    drop(&mut p, TransitionKind::CrossDissolve, clips[0], Edge::In, Align::Center).unwrap();
    assert_eq!(fades_on(&p, "V1"), [(0, 30, 0, false, true)]);
    // 두 클립 사이: 컷 끝(앞에), 컷 시작(뒤에), 컷 중앙. 같은 컷에 다시 놓으면 바꾼다.
    drop(&mut p, TransitionKind::DipToBlack, clips[0], Edge::Out, Align::End).unwrap();
    assert_eq!(fades_on(&p, "V1")[1], (90, 120, 120, true, true));
    drop(&mut p, TransitionKind::DipToBlack, clips[1], Edge::In, Align::Start).unwrap();
    assert_eq!(fades_on(&p, "V1")[1], (120, 150, 120, true, true));
    assert_eq!(p.history().last().unwrap().label, "비디오 전환 적용");
    let seq = p.sequence().unwrap();
    assert_eq!(seq.video_tracks()[0].transitions()[1].kind, TransitionKind::DipToBlack);
    // 소리 전환은 영상 클립에 놓을 수 없다.
    assert_eq!(
        drop(
            &mut p,
            TransitionKind::ConstantPower,
            clips[1],
            Edge::Out,
            Align::Center
        ),
        Err(EditError::NoEditPoint)
    );

    // 끝을 끌면 그쪽만 바뀐다. 이어 붙은 클립을 넘지 않고, 클립이 없는 쪽으로는 걸치지 않는다.
    let at_cut = p.sequence().unwrap().video_tracks()[0].transitions()[1].id;
    p.apply(EditCommand::SetTransitionSpan {
        transition: at_cut,
        before: 10,
        after: 20,
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "전환 지속 시간 설정");
    assert_eq!(fades_on(&p, "V1")[1], (110, 140, 120, true, true));
    p.apply(EditCommand::SetTransitionSpan {
        transition: at_cut,
        before: 500,
        after: 0,
    })
    .unwrap();
    assert_eq!(fades_on(&p, "V1")[1], (0, 120, 120, true, true));
    let fade_in = p.sequence().unwrap().video_tracks()[0].transitions()[0].id;
    p.apply(EditCommand::SetTransitionSpan {
        transition: fade_in,
        before: 15,
        after: 45,
    })
    .unwrap();
    assert_eq!(fades_on(&p, "V1")[0], (0, 45, 0, false, true));
    assert_eq!(
        p.apply(EditCommand::SetTransitionSpan {
            transition: fade_in,
            before: 0,
            after: 0,
        }),
        Err(EditError::NoTransition)
    );
}

/// 트랙의 (시작, 끝) 목록.
fn spans(p: &Project, name: &str) -> Vec<(i64, i64)> {
    lane(p, name).into_iter().map(|(s, e, _, _)| (s, e)).collect()
}

#[test]
fn trim_edit_moves_the_selected_edit_points_and_clamps_to_what_fits() {
    use katarina_core::{EditPoint, TrimBy, TrimKind};
    let mut p = split_twice();
    let v1 = ids_on(&p, "V1");
    let seq = p.sequence().unwrap();
    // 트림 편집(⇧T): 대상 트랙(V1·A1)마다 재생 헤드에 가장 가까운 롤 편집점, 120의 컷.
    let points = seq.nearest_edit_points(SeqFrame(118), TrimKind::Roll, true);
    assert_eq!(points.len(), 2);
    assert!(points.iter().all(|e| seq.edit_point_at(e) == Some(SeqFrame(120))));
    assert_eq!(seq.trim_sides(&points[0]), (Some(v1[0]), Some(v1[1])));
    let trim = |p: &mut Project, points: &[EditPoint], by: TrimBy| {
        p.apply(EditCommand::TrimEditPoints {
            points: points.to_vec(),
            by,
            linked: true,
        })
    };
    // ⌥⇧→: 롤은 컷을 옮기고 길이는 그대로다(연결된 소리도 한 번만).
    trim(&mut p, &points, TrimBy::Frames(5)).unwrap();
    assert_eq!(p.history().last().unwrap().label, "여러 프레임 앞으로 트림");
    assert_eq!(spans(&p, "V1"), [(0, 125), (125, 240), (240, 360)]);
    assert_eq!(spans(&p, "A1"), [(0, 125), (125, 240), (240, 360)]);
    // E: 재생 헤드까지.
    trim(&mut p, &points, TrimBy::To(SeqFrame(100))).unwrap();
    assert_eq!(p.history().last().unwrap().label, "선택한 편집을 재생 헤드까지 확장");
    assert_eq!(spans(&p, "V1"), [(0, 100), (100, 240), (240, 360)]);
    assert_eq!(
        trim(&mut p, &points, TrimBy::To(SeqFrame(100))),
        Err(EditError::Unchanged)
    );
    // 리플: 끝을 당기면 뒤가 따라온다.
    let ripple = [EditPoint {
        clip: v1[0],
        edge: Edge::Out,
        kind: TrimKind::Ripple,
    }];
    trim(&mut p, &ripple, TrimBy::Frames(-10)).unwrap();
    assert_eq!(p.history().last().unwrap().label, "여러 프레임 뒤로 트림");
    assert_eq!(spans(&p, "V1"), [(0, 90), (90, 230), (230, 350)]);
    assert_eq!(spans(&p, "A1"), [(0, 90), (90, 230), (230, 350)]);
    // 트림: 두 번째 클립의 머리를 3프레임 잘라 간격을 만들면, 첫 클립의 끝은 그 3프레임까지만 늘어난다.
    let head = [EditPoint {
        clip: v1[1],
        edge: Edge::In,
        kind: TrimKind::Trim,
    }];
    trim(&mut p, &head, TrimBy::Frames(3)).unwrap();
    let tail = [EditPoint {
        clip: v1[0],
        edge: Edge::Out,
        kind: TrimKind::Trim,
    }];
    trim(&mut p, &tail, TrimBy::Frames(5)).unwrap();
    assert_eq!(spans(&p, "V1"), [(0, 93), (93, 230), (230, 350)]);
    // 한 프레임도 안 되면 그 오류다(원본 앞).
    let first_in = [EditPoint {
        clip: v1[0],
        edge: Edge::In,
        kind: TrimKind::Trim,
    }];
    assert_eq!(
        trim(&mut p, &first_in, TrimBy::Frames(-1)),
        Err(EditError::OutOfSource(v1[0]))
    );
    assert_eq!(TrimKind::Ripple.next(), TrimKind::Roll);
    assert_eq!(TrimKind::Roll.next(), TrimKind::Trim);
    assert_eq!(TrimKind::Trim.next(), TrimKind::Ripple);
}

#[test]
fn q_w_trim_to_the_playhead_and_shift_q_w_extend_the_nearest_edit() {
    let to_playhead = |p: &mut Project, at: i64, next: bool, ripple: bool| {
        p.apply(EditCommand::TrimToPlayhead {
            clips: Vec::new(),
            at: SeqFrame(at),
            next,
            ripple,
        })
    };
    // Q: 이전 편집점(120)부터 재생 헤드(150)까지를 지우고 당긴다. 재생 헤드는 그 편집점으로 간다.
    let mut p = split_twice();
    p.set_playhead(SeqFrame(150));
    to_playhead(&mut p, 150, false, true).unwrap();
    assert_eq!(
        p.history().last().unwrap().label,
        "이전 편집점을 재생 헤드까지 리플 트림"
    );
    assert_eq!(spans(&p, "V1"), [(0, 120), (120, 210), (210, 330)]);
    assert_eq!(spans(&p, "A1"), [(0, 120), (120, 210), (210, 330)]);
    assert_eq!(p.playhead(), SeqFrame(120));
    // W: 재생 헤드(150)부터 다음 편집점(210)까지.
    to_playhead(&mut p, 150, true, true).unwrap();
    assert_eq!(spans(&p, "V1"), [(0, 120), (120, 150), (150, 270)]);
    // ⌥W: 지우기만 하고 당기지 않는다.
    let mut p = split_twice();
    to_playhead(&mut p, 150, true, false).unwrap();
    assert_eq!(p.history().last().unwrap().label, "다음 편집점을 재생 헤드까지 트림");
    assert_eq!(spans(&p, "V1"), [(0, 120), (120, 150), (240, 360)]);
    // 대상 트랙이 아니면 고른 클립의 트랙에서.
    let mut p = split_twice();
    target(&mut p, "V1", false);
    target(&mut p, "A1", false);
    assert_eq!(to_playhead(&mut p, 150, false, true), Err(EditError::NoClipAtPlayhead));
    let clip = ids_on(&p, "V1")[1];
    p.apply(EditCommand::TrimToPlayhead {
        clips: vec![clip],
        at: SeqFrame(150),
        next: false,
        ripple: true,
    })
    .unwrap();
    assert_eq!(spans(&p, "A1"), [(0, 120), (120, 210), (210, 330)]);

    // ⇧W: 재생 헤드 뒤의 가장 가까운 편집점(240)을 재생 헤드(200)로 굴린다. ⇧Q: 앞의 것(120)을 150으로.
    let mut p = split_twice();
    p.apply(EditCommand::ExtendEdit {
        at: SeqFrame(200),
        next: true,
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "다음 편집을 재생 헤드까지 확장");
    assert_eq!(spans(&p, "V1"), [(0, 120), (120, 200), (200, 360)]);
    assert_eq!(spans(&p, "A1"), [(0, 120), (120, 200), (200, 360)]);
    p.apply(EditCommand::ExtendEdit {
        at: SeqFrame(150),
        next: false,
    })
    .unwrap();
    assert_eq!(spans(&p, "V1"), [(0, 150), (150, 200), (200, 360)]);
    // 끝에 이웃이 없으면 그 끝을 다듬는다.
    p.apply(EditCommand::ExtendEdit {
        at: SeqFrame(300),
        next: true,
    })
    .unwrap();
    assert_eq!(spans(&p, "V1"), [(0, 150), (150, 200), (200, 300)]);
}
