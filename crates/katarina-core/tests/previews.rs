//! 렌더 파일(FilmCraft `crates/engine/src/previews_tests.rs`): 막대 색, 고친 구간만 바뀌는 해시(리플로 옮겨도,
//! 실행 취소하면 돌아온다), 렌더된 프레임을 렌더 파일에서 읽는 재생 계획.

use std::path::PathBuf;

use katarina_core::previews::{Need, PREVIEW_SOURCE, Part, Span, WHOLE};
use katarina_core::{
    EditCommand, FrameRate, FxKind, MediaInfo, MediaKind, Project, SeqFrame, SrcFrame, VideoStreamInfo,
};

/// 1280×720 30fps 영상 300프레임을 0·100·200에서 나눈 세 클립(가운데에 효과).
fn project() -> (Project, [katarina_core::ClipId; 3]) {
    let mut p = Project::new();
    p.load_media(MediaInfo {
        path: PathBuf::from("/videos/screen.mp4"),
        kind: MediaKind::Movie,
        frame_rate: FrameRate::new(30, 1).unwrap(),
        frame_count: 300,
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
    });
    for at in [100, 200] {
        p.apply(EditCommand::AddEdit { at: SeqFrame(at) }).unwrap();
    }
    let clips: Vec<_> = p.sequence().unwrap().video_tracks()[0]
        .clips()
        .iter()
        .map(|c| c.id)
        .collect();
    p.apply(EditCommand::ApplyFx {
        clips: vec![clips[1]],
        kind: FxKind::GaussianBlur,
    })
    .unwrap();
    (p, [clips[0], clips[1], clips[2]])
}

fn spans(p: &Project) -> Vec<Span> {
    p.render_plan().unwrap().preview_spans()
}

#[test]
fn effects_are_red_plain_clips_have_no_bar_and_hashes_follow_the_content() {
    let (mut p, [first, middle, _]) = project();
    let before = spans(&p);
    let shape: Vec<(i64, i64, Need)> = before.iter().map(|s| (s.start.0, s.frames, s.need)).collect();
    assert_eq!(
        shape,
        [(0, 100, Need::None), (100, 100, Need::Render), (200, 100, Need::None)]
    );
    assert!(before.iter().all(|s| s.hash.len() == 32));
    assert_ne!(before[0].hash, before[2].hash, "different source frames");

    // 앞 클립을 리플 삭제하면 효과 구간이 앞으로 오지만 해시는 그대로다.
    p.apply(EditCommand::RippleDelete { clips: vec![first] }).unwrap();
    let moved = spans(&p);
    assert_eq!((moved[0].start, moved[0].need), (SeqFrame(0), Need::Render));
    assert_eq!(moved[0].hash, before[1].hash);
    p.undo();
    assert_eq!(spans(&p), before);

    // 효과 값을 바꾸면 그 구간만 새 해시다. 실행 취소하면 돌아온다.
    let fx = &p.sequence().unwrap().clip(middle).unwrap().1.fx[0];
    let mut values: Vec<i32> = (0..fx.kind.params().len()).map(|i| fx.value(i)).collect();
    values[0] += 10;
    p.apply(EditCommand::SetFx {
        clip: middle,
        index: 0,
        values,
        reset: false,
        at: SeqFrame(100),
    })
    .unwrap();
    let edited = spans(&p);
    assert_ne!(edited[1].hash, before[1].hash);
    assert_eq!(
        (edited[0].hash.as_str(), edited[2].hash.as_str()),
        (before[0].hash.as_str(), before[2].hash.as_str())
    );
    p.undo();
    assert_eq!(spans(&p), before);

    // 이름은 그림을 바꾸지 않는다.
    let item = p.assets()[0].id;
    p.apply(EditCommand::RenameItem {
        item,
        name: "다른 이름".into(),
    })
    .unwrap();
    assert_eq!(spans(&p), before);
}

#[test]
fn rendered_frames_are_read_from_their_files() {
    let (p, _) = project();
    let plan = p.render_plan().unwrap();
    let spans = plan.preview_spans();
    assert!(
        plan.with_previews(&spans, &|_| Vec::new()).is_none(),
        "nothing rendered"
    );

    // 효과 구간의 20~50프레임만 렌더됐다.
    let file = PathBuf::from("/previews/part.mov");
    let middle = spans[1].hash.clone();
    let swapped = plan
        .with_previews(&spans, &|hash| {
            if hash == middle {
                vec![Part {
                    off: 20,
                    len: 30,
                    path: file.clone(),
                }]
            } else {
                Vec::new()
            }
        })
        .unwrap();
    let original = plan.segments.iter().find(|s| s.seq_start == SeqFrame(100)).unwrap();
    let pieces: Vec<_> = swapped
        .segments
        .iter()
        .filter(|s| (100..200).contains(&s.seq_start.0))
        .collect();
    assert_eq!(pieces.len(), 3, "{pieces:?}");
    assert_eq!(
        (pieces[0].seq_start, pieces[0].frames(), pieces[0].fx),
        (SeqFrame(100), 20, original.fx)
    );
    let preview = swapped.asset(pieces[1].asset.unwrap()).unwrap();
    assert!(preview.id.0 >= PREVIEW_SOURCE);
    assert_eq!(preview.info.path, file);
    assert_eq!(
        (pieces[1].seq_start, pieces[1].src_in, pieces[1].src_out),
        (SeqFrame(120), SrcFrame(0), SrcFrame(30))
    );
    assert_eq!((pieces[1].fx, pieces[1].stack, pieces[1].timing), (None, None, None));
    assert_eq!(
        (pieces[2].seq_start, pieces[2].src_in, pieces[2].fx),
        (SeqFrame(150), SrcFrame(original.src_in.0 + 50), original.fx)
    );
    assert_eq!(swapped.total_frames, plan.total_frames);

    // 구간 전체를 담은 파일은 구간 전체를 바꾼다.
    let whole = plan
        .with_previews(&spans, &|hash| {
            (hash == middle)
                .then(|| Part {
                    off: 0,
                    len: WHOLE,
                    path: file.clone(),
                })
                .into_iter()
                .collect()
        })
        .unwrap();
    let piece = whole.segments.iter().find(|s| s.seq_start == SeqFrame(100)).unwrap();
    assert_eq!((piece.frames(), piece.src_in, piece.fx), (100, SrcFrame(0), None));
}
