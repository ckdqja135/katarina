//! 그래픽 클립: 새 그래픽을 놓을 트랙, 레이어 더하기·바꾸기·지우기·순서, 렌더 계획의 그림 원본, 되돌리기.

use std::path::PathBuf;

use katarina_core::graphic::{GraphicEdit, ShapeLayer, TextLayer};
use katarina_core::{
    AudioStreamInfo, EditCommand, FrameRate, GRAPHIC_ASSET, GraphicLayer, MediaInfo, MediaKind, Project, SeqFrame,
    VideoStreamInfo,
};

/// 12초 1280×720 영상 하나를 V1·A1에 놓은 프로젝트.
fn loaded() -> Project {
    let rate = FrameRate::new(30, 1).unwrap();
    let info = MediaInfo {
        path: PathBuf::from("/videos/해변.mp4"),
        kind: MediaKind::Movie,
        frame_rate: rate,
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

fn text(t: &str) -> Box<GraphicLayer> {
    Box::new(GraphicLayer::text(TextLayer {
        text: t.into(),
        ..TextLayer::default()
    }))
}

#[test]
fn a_new_graphic_goes_above_the_clips_at_the_playhead() {
    let mut p = loaded();
    p.apply(EditCommand::NewGraphic {
        layer: text("제목"),
        at: SeqFrame(30),
    })
    .unwrap();
    let seq = p.sequence().unwrap();
    let v2 = &seq.video_tracks()[1];
    let clip = &v2.clips()[0];
    assert_eq!(
        (clip.start, clip.frames, clip.asset),
        (SeqFrame(30), 150, GRAPHIC_ASSET)
    );
    let g = clip.graphic.as_ref().unwrap();
    assert_eq!((g.width, g.height), (1280, 720));
    assert_eq!(g.layers[0].uid, 1);
    assert_eq!(g.clip_name(), "제목");
    assert_eq!(p.selection(), [clip.id]);
    assert_eq!(p.history().last().map(|h| h.label), Some("새 그래픽"));
    // 렌더 계획: 그 내용의 그림을 원본으로 읽는다.
    let plan = p.render_plan().unwrap();
    assert_eq!(plan.graphics.len(), 1);
    let source = plan.asset(g.source_id()).unwrap();
    assert_eq!(source.info.kind, MediaKind::Graphic);
    assert!(source.info.path.to_string_lossy().ends_with(".pam"));
    assert!(plan.frame_at(SeqFrame(40)).is_some());
    // 같은 자리에 또 만들면 그 위 트랙(없으면 새 트랙).
    p.apply(EditCommand::NewGraphic {
        layer: text("둘째"),
        at: SeqFrame(30),
    })
    .unwrap();
    assert_eq!(p.sequence().unwrap().video_tracks()[2].clips().len(), 1);
    p.apply(EditCommand::NewGraphic {
        layer: text("셋째"),
        at: SeqFrame(30),
    })
    .unwrap();
    assert_eq!(p.sequence().unwrap().video_tracks().len(), 4);
    // 그래픽 클립도 다른 클립처럼 늘리고 옮긴다(길이가 정해져 있지 않다).
    assert_eq!(p.asset(GRAPHIC_ASSET).map(|a| a.info.kind), Some(MediaKind::Graphic));
}

#[test]
fn layers_are_added_changed_reordered_removed_and_undone() {
    let mut p = loaded();
    p.apply(EditCommand::NewGraphic {
        layer: text("A"),
        at: SeqFrame(0),
    })
    .unwrap();
    let clip = p.selection()[0];
    let layers = |p: &Project| {
        p.sequence()
            .unwrap()
            .clip(clip)
            .unwrap()
            .1
            .graphic
            .clone()
            .unwrap()
            .layers
            .clone()
    };
    p.apply(EditCommand::AddGraphicLayer {
        clip,
        layer: Box::new(GraphicLayer::shape(ShapeLayer::default())),
    })
    .unwrap();
    assert_eq!(layers(&p).len(), 2);
    assert_eq!(layers(&p)[1].uid, 2);
    let mut moved = layers(&p)[0].clone();
    moved.transform.position = Some((1000, 2000));
    p.apply(EditCommand::SetGraphicLayers {
        clip,
        layers: vec![(0, moved)],
        edit: GraphicEdit::Move,
    })
    .unwrap();
    assert_eq!(layers(&p)[0].transform.position, Some((1000, 2000)));
    assert_eq!(p.history().last().map(|h| h.label), Some("그래픽 레이어 이동"));
    p.apply(EditCommand::MoveGraphicLayer { clip, from: 0, to: 1 }).unwrap();
    assert!(layers(&p)[1].as_text().is_some());
    p.apply(EditCommand::RemoveGraphicLayer { clip, index: 0 }).unwrap();
    assert_eq!(layers(&p).len(), 1);
    p.undo();
    p.undo();
    assert!(layers(&p)[0].as_text().is_some());
    // 내용이 바뀌면 렌더 계획의 그림도 바뀐다.
    let before = p.render_plan().unwrap().graphics[0].0;
    p.redo();
    assert_ne!(p.render_plan().unwrap().graphics[0].0, before);
}
