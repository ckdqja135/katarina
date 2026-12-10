//! 다른 비디오 트랙을 읽는 효과(트랙 매트 키, 복합 흐림, 그레이디언트 와이프(레거시))의 렌더 계획: 읽는 트랙만
//! 그린 층, 그 트랙의 자르는 곳에서 나누는 구간, 없는 트랙과 순환.

use std::path::PathBuf;

use katarina_core::{
    ClipId, EditCommand, FrameRate, Fx, FxKind, MediaInfo, MediaKind, PlaceTrack, Project, RenderPlan, Segment,
    SeqFrame, Stack, Tick, TrackChange, VideoStreamInfo,
};

fn media(name: &str) -> MediaInfo {
    MediaInfo {
        path: PathBuf::from(format!("/videos/{name}.mp4")),
        kind: MediaKind::Movie,
        frame_rate: FrameRate::new(30, 1).unwrap(),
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
    }
}

/// V1에 바다(0–360), V2에 산(0–120), V3에 글자(0–60)를 놓고 V3를 숨긴 프로젝트와 V2 클립.
fn three_tracks() -> (Project, ClipId) {
    let mut p = Project::new();
    p.load_media(media("바다"));
    for (name, track, frames) in [("산", 1, 120), ("글자", 2, 60)] {
        p.apply(EditCommand::Import(media(name))).unwrap();
        let asset = p.assets().last().unwrap().id;
        let id = p.sequence().unwrap().video_tracks()[track].id;
        p.apply(EditCommand::Place {
            asset,
            source_in: Tick(0),
            frames,
            at: SeqFrame(0),
            video: Some(PlaceTrack::Track(id)),
            audio: None,
            insert: false,
        })
        .unwrap();
    }
    let v3 = p.sequence().unwrap().video_tracks()[2].id;
    p.apply(EditCommand::Track {
        track: v3,
        change: TrackChange::Enable(false),
    })
    .unwrap();
    let clip = p.sequence().unwrap().video_tracks()[1].clips()[0].id;
    (p, clip)
}

/// 클립에 효과를 걸고 `changes`의 값으로 바꾼다.
fn apply(p: &mut Project, clip: ClipId, kind: FxKind, changes: &[(usize, i32)]) {
    p.apply(EditCommand::ApplyFx {
        clips: vec![clip],
        kind,
    })
    .unwrap();
    let index = p.sequence().unwrap().clip(clip).unwrap().1.fx.len() - 1;
    let mut values = Fx::new(kind).values;
    for (i, v) in changes {
        values[*i] = *v;
    }
    p.apply(EditCommand::SetFx {
        clip,
        index,
        values,
        reset: false,
        at: SeqFrame(0),
    })
    .unwrap();
}

fn stack_at(plan: &RenderPlan, at: i64) -> (&Segment, &Stack) {
    let segment = plan
        .segments
        .iter()
        .find(|s| s.seq_start.0 <= at && at < s.seq_end().0)
        .unwrap();
    (segment, &plan.stacks[segment.stack.unwrap()])
}

#[test]
fn a_track_matte_reads_the_hidden_track_and_splits_at_its_cut() {
    let (mut p, clip) = three_tracks();
    let text = p.assets()[2].id;
    // 매트: 비디오 3.
    apply(&mut p, clip, FxKind::TrackMatteKey, &[(0, 3)]);
    let plan = p.render_plan().unwrap();
    // 숨긴 V3의 끝(60)에서도 구간이 나뉜다.
    let starts: Vec<i64> = plan.segments.iter().map(|s| s.seq_start.0).collect();
    assert_eq!(starts, vec![0, 60, 120]);
    // 0–60: V3만 그린 층(글자 클립 하나)을 읽는다. 매트 키가 있는 층은 화면을 가리지 않아 V1도 그린다.
    let (segment, stack) = stack_at(&plan, 10);
    assert_eq!(stack.layers.len(), 2);
    let [(2, Some(i))] = stack.tracks[..] else {
        panic!("{:?}", stack.tracks)
    };
    let alone = &plan.stacks[i];
    assert_eq!(alone.layers.len(), 1);
    assert_eq!(alone.layers[0].asset, text);
    assert_eq!(alone.layers[0].src_in(segment).0, 0);
    // 60–120: V3가 비어 투명한 화면을 읽는다.
    let (_, stack) = stack_at(&plan, 90);
    assert_eq!(stack.tracks, vec![(2, None)]);
    // 120 뒤는 V1만 보인다.
    assert!(plan.segments[2].stack.is_none());
}

#[test]
fn the_read_tracks_picture_starts_where_the_segment_does() {
    // 재생 위치에서 자른 계획도 읽는 트랙의 같은 자리를 읽는다(층의 위치는 맨 위 층에서 센다).
    let (mut p, clip) = three_tracks();
    apply(&mut p, clip, FxKind::GradientWipeLegacy, &[(0, 500), (2, 3)]);
    let plan = p.render_plan().unwrap();
    let tail = plan.tail_from(SeqFrame(25));
    let stack = &plan.stacks[tail[0].stack.unwrap()];
    let alone = &plan.stacks[stack.tracks[0].1.unwrap()];
    assert_eq!(alone.layers[0].src_in(&tail[0]).0, 25);
}

#[test]
fn a_missing_track_or_no_change_reads_nothing() {
    // 비디오 8은 없다: 트랙을 고르지 않은 것과 같다(FilmCraft는 복합 흐림이 자기 밝기를 읽는다).
    let (mut p, clip) = three_tracks();
    apply(&mut p, clip, FxKind::CompoundBlur, &[(0, 8)]);
    let plan = p.render_plan().unwrap();
    let starts: Vec<i64> = plan.segments.iter().map(|s| s.seq_start.0).collect();
    assert_eq!(starts, vec![0, 120]);
    // 자기 밝기를 읽는 복합 흐림은 그림을 가리는 채라 산 클립만 그린다.
    let look = &plan.looks[plan.segments[0].fx.unwrap()];
    assert_eq!(look[0].value(0), 0);
    assert!(plan.stacks.iter().all(|s| s.tracks.is_empty()));
    // 완료 0인 그레이디언트 와이프는 아무것도 하지 않아 트랙을 읽지 않는다.
    let (mut p, clip) = three_tracks();
    apply(&mut p, clip, FxKind::GradientWipeLegacy, &[(2, 3)]);
    let plan = p.render_plan().unwrap();
    assert!(plan.stacks.iter().all(|s| s.tracks.is_empty()));
}

#[test]
fn a_track_that_reads_itself_ends_in_an_empty_picture() {
    // V2가 V2를 매트로 읽으면 V2만 그린 층이 다시 V2를 읽는다: 순환이라 거기서 빈 화면이다.
    let (mut p, clip) = three_tracks();
    apply(&mut p, clip, FxKind::TrackMatteKey, &[(0, 2)]);
    let plan = p.render_plan().unwrap();
    let (_, stack) = stack_at(&plan, 10);
    let [(1, Some(i))] = stack.tracks[..] else {
        panic!("{:?}", stack.tracks)
    };
    assert_eq!(plan.stacks[i].tracks, vec![(1, None)]);
    // V2와 V3가 서로를 읽어도 두 단계에서 멈춘다.
    let (mut p, clip) = three_tracks();
    apply(&mut p, clip, FxKind::TrackMatteKey, &[(0, 3)]);
    let text = p.sequence().unwrap().video_tracks()[2].clips()[0].id;
    apply(&mut p, text, FxKind::TrackMatteKey, &[(0, 2)]);
    let plan = p.render_plan().unwrap();
    let (_, stack) = stack_at(&plan, 10);
    let v3 = &plan.stacks[stack.tracks[0].1.unwrap()];
    let v2 = &plan.stacks[v3.tracks[0].1.unwrap()];
    assert_eq!(v2.tracks, vec![(2, None)]);
}
