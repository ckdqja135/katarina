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
        timecode: None,
        synthetic: None,
        identity: None,
        image_sequence: None,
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
    assert!(source.info.path.to_string_lossy().ends_with(".qoi"));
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

#[test]
fn caption_tags_become_character_styles() {
    use katarina_core::graphic::caption_runs;
    let (text, runs) = caption_runs("<i>안녕</i> <B>세상</b> &amp; <font color=red>끝</font> 1 <2");
    assert_eq!(text, "안녕 세상 & 끝 1 <2");
    assert_eq!(runs.len(), 2);
    assert_eq!(
        (runs[0].start, runs[0].end, runs[0].style.faux_italic),
        (0, 2, Some(true))
    );
    assert_eq!(
        (runs[1].start, runs[1].end, runs[1].style.faux_bold),
        (3, 5, Some(true))
    );
}

#[test]
fn captions_are_upgraded_to_graphic_clips_in_one_step() {
    use katarina_core::{CaptionAlign, CaptionAnchor, CaptionStyle};
    let mut p = loaded();
    p.apply(EditCommand::AddCaption { at: SeqFrame(30) }).unwrap();
    let id = p.selected_captions()[0];
    p.apply(EditCommand::SetCaptionText {
        caption: id,
        text: "첫 줄\n<u>둘째</u> 줄".into(),
    })
    .unwrap();
    let track = p.sequence().unwrap().caption_tracks()[0].id;
    p.apply(EditCommand::SetCaptionStyle {
        track,
        style: Box::new(CaptionStyle {
            align: CaptionAlign::Left,
            anchor: CaptionAnchor::Top,
            outline: 20,
            ..CaptionStyle::default()
        }),
    })
    .unwrap();
    let steps = p.history().len();
    p.apply(EditCommand::UpgradeCaptions { captions: vec![id] }).unwrap();
    assert_eq!(p.history().len(), steps + 1);
    assert_eq!(p.history().last().unwrap().label, "자막을 그래픽으로 변환");
    let seq = p.sequence().unwrap();
    assert!(seq.caption_tracks()[0].captions().is_empty(), "the caption is gone");
    assert!(p.selected_captions().is_empty());
    let clip = seq.clips().find(|c| c.graphic.is_some()).expect("a graphic clip");
    assert_eq!(p.selection(), [clip.id]);
    // 자막 자리와 길이(3초), 영상 위 트랙.
    assert_eq!((clip.start, clip.frames), (SeqFrame(30), 90));
    assert_eq!(seq.video_tracks()[1].clips()[0].id, clip.id);
    let layer = &clip.graphic.as_ref().unwrap().layers[0];
    let t = layer.as_text().unwrap();
    assert_eq!(t.text, "첫 줄\n둘째 줄");
    // 720줄: 54px × 2/3 = 36px. 왼쪽 정렬은 너비의 10 %, 위는 여백(8 %) + 크기.
    assert_eq!(t.size, 360);
    assert_eq!(layer.transform.position, Some((1280, 936)));
    assert_eq!((t.runs.len(), t.runs[0].start, t.runs[0].end), (1, 4, 6));
    assert_eq!(t.runs[0].style.underline, Some(true));
    assert!(layer.look.background && layer.look.stroke.on);
    assert_eq!(layer.look.background_opacity, 749);
    // 되돌리면 자막이 돌아온다.
    p.undo();
    assert_eq!(p.sequence().unwrap().caption_tracks()[0].captions().len(), 1);
}

#[test]
fn fonts_are_listed_and_replaced_across_layers_runs_and_captions() {
    use katarina_core::graphic_design::{CharStyle, StyleRun};
    let mut p = loaded();
    let mut layer = GraphicLayer::text(TextLayer {
        text: "제목".into(),
        font: "Noto Serif".into(),
        font_style: "Bold".into(),
        runs: vec![StyleRun {
            start: 0,
            end: 1,
            style: CharStyle {
                font: Some("noto serif".into()),
                ..CharStyle::default()
            },
        }],
        ..TextLayer::default()
    });
    layer.uid = 1;
    p.apply(EditCommand::NewGraphic {
        layer: Box::new(layer),
        at: SeqFrame(0),
    })
    .unwrap();
    p.apply(EditCommand::AddCaption { at: SeqFrame(0) }).unwrap();
    let used = p.fonts_used();
    let pairs: Vec<(&str, &str, usize)> = used.iter().map(|u| (&*u.family, &*u.style, u.uses)).collect();
    assert_eq!(pairs, [("Inter", "SemiBold", 1), ("Noto Serif", "Bold", 2)]);
    assert_eq!(p.font_replacements("NOTO SERIF", "Inter"), 2);
    p.apply(EditCommand::ReplaceFonts {
        from: "noto serif".into(),
        to: "Inter".into(),
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "글꼴 바꾸기");
    let used = p.fonts_used();
    let pairs: Vec<(&str, &str, usize)> = used.iter().map(|u| (&*u.family, &*u.style, u.uses)).collect();
    // 스타일은 그대로다.
    assert_eq!(pairs, [("Inter", "Bold", 2), ("Inter", "SemiBold", 1)]);
    assert!(
        p.apply(EditCommand::ReplaceFonts {
            from: " ".into(),
            to: "Inter".into(),
        })
        .is_err()
    );
}

#[test]
fn templates_are_placed_fitted_in_one_step() {
    use katarina_core::template::builtins;
    let mut p = loaded();
    let credits = builtins().remove(4);
    p.apply(EditCommand::ApplyTemplate {
        template: Box::new(credits.clone()),
        at: SeqFrame(15),
        track: None,
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "그래픽 템플릿 적용");
    let seq = p.sequence().unwrap();
    let clip = seq.clips().find(|c| c.graphic.is_some()).unwrap();
    assert_eq!(p.selection(), [clip.id]);
    // 12초, 1280×720(2/3배)에 맞춰.
    assert_eq!((clip.start, clip.frames), (SeqFrame(15), 360));
    let g = clip.graphic.as_ref().unwrap();
    assert_eq!((g.width, g.height), (1280, 720));
    assert_eq!(g.layers[0].transform.scale, 667);
    assert_eq!(g.roll, credits.roll);
    assert_eq!(g.template.as_ref().unwrap().name, "엔딩 크레딧 – 롤");
    assert_eq!(g.layers.iter().map(|l| l.uid).collect::<Vec<_>>(), [1, 2]);
    // 고른 트랙이 차 있으면 거부한다.
    let v1 = seq.video_tracks()[0].id;
    assert!(
        p.apply(EditCommand::ApplyTemplate {
            template: Box::new(credits),
            at: SeqFrame(0),
            track: Some(v1),
        })
        .is_err()
    );
}

#[test]
fn source_graphics_are_shared_by_every_clip_that_uses_them() {
    let mut p = loaded();
    p.apply(EditCommand::NewGraphic {
        layer: text("공유 제목"),
        at: SeqFrame(0),
    })
    .unwrap();
    let first = p.selection()[0];
    p.apply(EditCommand::UpgradeToSourceGraphic { clip: first }).unwrap();
    assert_eq!(p.history().last().unwrap().label, "소스 그래픽으로 변환");
    let items = p.source_graphics();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].name(), "공유 제목");
    let item = items[0].id;
    let seq = p.sequence().unwrap();
    assert_eq!(seq.clip(first).unwrap().1.asset, item);
    // 다시 바꾸면 거부한다.
    assert!(p.apply(EditCommand::UpgradeToSourceGraphic { clip: first }).is_err());

    // 프로젝트 패널의 항목을 다른 자리에 놓으면 같은 그래픽을 받는다.
    p.apply(EditCommand::Overwrite {
        asset: item,
        source_in: katarina_core::Tick(0),
        frames: 60,
        at: SeqFrame(200),
    })
    .unwrap();
    let seq = p.sequence().unwrap();
    let second = seq
        .clips()
        .find(|c| c.asset == item && c.id != first)
        .expect("a second instance");
    assert_eq!(second.graphic, seq.clip(first).unwrap().1.graphic);
    let second = second.id;

    // 한 클립을 고치면 다른 클립도 같아진다.
    let mut layer = p
        .sequence()
        .unwrap()
        .clip(second)
        .unwrap()
        .1
        .graphic
        .as_ref()
        .unwrap()
        .layers[0]
        .clone();
    if let katarina_core::graphic::Content::Text(t) = &mut layer.content {
        t.text = "바꾼 제목".into();
    }
    p.apply(EditCommand::SetGraphicLayers {
        clip: second,
        layers: vec![(0, layer)],
        edit: GraphicEdit::Text,
    })
    .unwrap();
    let text_of = |p: &Project, clip| match &p
        .sequence()
        .unwrap()
        .clip(clip)
        .unwrap()
        .1
        .graphic
        .as_ref()
        .unwrap()
        .layers[0]
        .content
    {
        katarina_core::graphic::Content::Text(t) => t.text.clone(),
        _ => unreachable!(),
    };
    assert_eq!(text_of(&p, first), "바꾼 제목");
    // 프로젝트 파일에 남는다.
    let reopened = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(reopened.source_graphics().len(), 1);
    assert_eq!(text_of(&reopened, second), "바꾼 제목");
    // 되돌리면 둘 다 돌아간다.
    p.undo();
    assert_eq!(text_of(&p, first), "공유 제목");
    assert_eq!(text_of(&p, second), "공유 제목");
}

#[test]
fn projects_with_graphic_clips_reopen() {
    let mut p = loaded();
    p.apply(EditCommand::NewGraphic {
        layer: text("제목"),
        at: SeqFrame(0),
    })
    .unwrap();
    let mut reopened = Project::from_json(&p.to_json()).unwrap();
    assert!(reopened.sequence().unwrap().clips().any(|c| c.graphic.is_some()));
    // 다시 연 프로젝트에서도 편집할 수 있다(새 번호가 넘치지 않는다).
    reopened
        .apply(EditCommand::NewGraphic {
            layer: text("둘째"),
            at: SeqFrame(200),
        })
        .unwrap();
    assert_eq!(
        reopened
            .sequence()
            .unwrap()
            .clips()
            .filter(|c| c.graphic.is_some())
            .count(),
        2
    );
}
