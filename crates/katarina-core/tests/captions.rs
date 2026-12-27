//! 자막: 추가·고치기·옮기기·다듬기·지우기, 리플 편집 따라가기, SRT, 저장.

use std::path::PathBuf;

use katarina_core::{
    AudioStreamInfo, CaptionId, Edge, EditCommand, EditError, FrameRate, MediaInfo, MediaKind, Project, SeqFrame,
    TrackChange, VideoStreamInfo, parse_srt, write_srt,
};

fn fps30() -> FrameRate {
    FrameRate::new(30, 1).unwrap()
}

#[test]
fn srt_times_with_stray_letters_are_skipped() {
    // 밀리초 세 바이트째가 한글 가운데여도 멈추지 않는다.
    let srt = "1\n00:00:01,1초 --> 00:00:02,000\n앞\n\n2\n00:00:03,5 --> 00:00:04,000\n뒤\n";
    let cues = parse_srt(srt, fps30());
    assert_eq!(cues.len(), 1);
    assert_eq!((cues[0].start, cues[0].text.as_str()), (105, "뒤"));
}

/// 12초(360프레임) 영상 하나를 가져와 V1·A1에 놓은 프로젝트.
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
    p.load_media(info);
    p
}

/// 자막 트랙들의 자막: (트랙 이름, 시작, 끝, 글).
fn captions(p: &Project) -> Vec<(String, i64, i64, String)> {
    p.sequence()
        .unwrap()
        .caption_tracks()
        .iter()
        .flat_map(|t| {
            t.captions()
                .iter()
                .map(|c| (t.name.clone(), c.start.0, c.end().0, c.text.clone()))
        })
        .collect()
}

fn caption(name: &str, start: i64, end: i64, text: &str) -> (String, i64, i64, String) {
    (name.to_string(), start, end, text.to_string())
}

fn ids(p: &Project) -> Vec<CaptionId> {
    let seq = p.sequence().unwrap();
    seq.caption_tracks()
        .iter()
        .flat_map(|t| t.captions().iter().map(|c| c.id))
        .collect()
}

fn add(p: &mut Project, at: i64) -> Result<(), EditError> {
    p.apply(EditCommand::AddCaption { at: SeqFrame(at) })
}

#[test]
fn a_caption_is_added_at_the_playhead_for_three_seconds() {
    let mut p = loaded();
    assert!(p.sequence().unwrap().caption_tracks().is_empty());
    add(&mut p, 30).unwrap();
    // 자막 트랙이 없으면 C1이 생기고, 새 자막이 골라진다.
    assert_eq!(captions(&p), [caption("C1", 30, 120, "새 자막")]);
    assert_eq!(p.history().last().unwrap().label, "자막 추가");
    assert_eq!(p.selected_captions(), ids(&p));
    assert!(p.selection().is_empty());
    // 그 자리에 자막이 있으면 넣지 않고, 다음 자막에 닿으면 그 앞까지만 넣는다.
    assert_eq!(add(&mut p, 100), Err(EditError::CaptionHere));
    add(&mut p, 0).unwrap();
    assert_eq!(captions(&p)[0], caption("C1", 0, 30, "새 자막"));
    // 영상 뒤에 놓은 자막도 보이도록 시퀀스가 늘어난다.
    add(&mut p, 350).unwrap();
    assert_eq!(p.duration(), 440);
    p.undo();
    assert_eq!(p.duration(), 360);
}

#[test]
fn captions_are_edited_moved_trimmed_and_deleted_without_overlapping() {
    let mut p = loaded();
    add(&mut p, 0).unwrap();
    add(&mut p, 120).unwrap();
    let [first, second] = ids(&p)[..] else { panic!() };
    p.apply(EditCommand::SetCaptionText {
        caption: first,
        text: "안녕하세요\n반가워요".into(),
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "자막 텍스트 편집");
    assert_eq!(captions(&p)[0].3, "안녕하세요\n반가워요");
    // 옮기기: 다른 자막과 겹치거나 0 앞으로 가면 거부한다.
    let shift = |p: &mut Project, delta| {
        p.apply(EditCommand::MoveCaptions {
            captions: vec![second],
            delta,
        })
    };
    assert_eq!(shift(&mut p, -40), Err(EditError::CaptionOverlap));
    shift(&mut p, 30).unwrap();
    assert_eq!(captions(&p)[1], caption("C1", 150, 240, "새 자막"));
    assert_eq!(
        p.apply(EditCommand::MoveCaptions {
            captions: vec![first],
            delta: -1
        }),
        Err(EditError::BeforeStart)
    );
    // 다듬기: 이웃과 겹치거나 1프레임보다 짧아지면 거부한다.
    let trim = |p: &mut Project, caption, edge, delta| p.apply(EditCommand::TrimCaption { caption, edge, delta });
    trim(&mut p, first, Edge::Out, 60).unwrap();
    assert_eq!(captions(&p)[0], caption("C1", 0, 150, "안녕하세요\n반가워요"));
    assert_eq!(trim(&mut p, first, Edge::Out, 1), Err(EditError::CaptionOverlap));
    assert_eq!(trim(&mut p, second, Edge::In, 90), Err(EditError::TooShortCaption));
    trim(&mut p, second, Edge::In, 10).unwrap();
    assert_eq!(captions(&p)[1], caption("C1", 160, 240, "새 자막"));
    // 지우기.
    p.apply(EditCommand::DeleteCaptions { captions: vec![second] }).unwrap();
    assert_eq!(p.history().last().unwrap().label, "자막 삭제");
    assert_eq!(captions(&p).len(), 1);
    // 잠긴 자막 트랙은 바뀌지 않는다.
    let c1 = p.sequence().unwrap().caption_tracks()[0].id;
    p.apply(EditCommand::Track {
        track: c1,
        change: TrackChange::Lock(true),
    })
    .unwrap();
    assert_eq!(shift(&mut p, 1), Err(EditError::NoCaption));
    assert_eq!(
        p.apply(EditCommand::DeleteCaptions { captions: vec![first] }),
        Err(EditError::TrackLocked(c1))
    );
}

#[test]
fn captions_follow_ripple_edits_while_sync_locked() {
    let mut p = loaded();
    p.apply(EditCommand::AddEdit { at: SeqFrame(120) }).unwrap();
    p.apply(EditCommand::AddEdit { at: SeqFrame(240) }).unwrap();
    // 첫 클립 안, 지울 가운데 클립에 걸친 자막, 그 안의 자막, 뒤 클립의 자막.
    // 뒤에서부터 넣어 앞 자막이 다음 자막 앞에서 끝나게 한다.
    for at in [300, 150, 100, 10] {
        add(&mut p, at).unwrap();
    }
    assert_eq!(
        captions(&p).iter().map(|c| (c.1, c.2)).collect::<Vec<_>>(),
        [(10, 100), (100, 150), (150, 240), (300, 390)]
    );
    // 가운데 클립 [120, 240)을 리플 삭제하면: 걸친 자막은 잘리고, 그 안의 자막은 사라지고, 뒤 자막은 당겨진다.
    let middle = p.sequence().unwrap().video_tracks()[0].clips()[1].id;
    p.apply(EditCommand::RippleDelete { clips: vec![middle] }).unwrap();
    assert_eq!(
        captions(&p).iter().map(|c| (c.1, c.2)).collect::<Vec<_>>(),
        [(10, 100), (100, 120), (180, 270)]
    );
    p.undo();
    // 삽입은 뒤 자막을 민다.
    let source = p.assets()[0].id;
    p.apply(EditCommand::Insert {
        asset: source,
        source_in: katarina_core::Tick(0),
        frames: 30,
        at: SeqFrame(240),
    })
    .unwrap();
    assert_eq!(captions(&p)[3].1, 330);
    p.undo();
    // 동기화 잠금을 끄면 그대로 둔다.
    let c1 = p.sequence().unwrap().caption_tracks()[0].id;
    p.apply(EditCommand::Track {
        track: c1,
        change: TrackChange::SyncLock(false),
    })
    .unwrap();
    p.apply(EditCommand::RippleDelete { clips: vec![middle] }).unwrap();
    assert_eq!(captions(&p)[3].1, 300);
}

#[test]
fn srt_files_are_read_and_written_and_imported_as_a_new_track() {
    let rate = fps30();
    let srt = "\u{feff}1\r\n00:00:01,000 --> 00:00:02,500\r\n첫 줄\r\n둘째 줄\r\n\r\n2\r\n00:00:03.000 --> 00:00:04,000\r\nSecond\r\n\r\n00:00:05,000 --> 00:00:06,000\r\n번호 없음\r\n\r\n깨진 묶음\r\n";
    let cues = parse_srt(srt, rate);
    assert_eq!(
        cues.iter()
            .map(|c| (c.start, c.end, c.text.as_str()))
            .collect::<Vec<_>>(),
        [(30, 75, "첫 줄\n둘째 줄"), (90, 120, "Second"), (150, 180, "번호 없음")]
    );
    let mut p = loaded();
    add(&mut p, 0).unwrap();
    p.apply(EditCommand::ImportCaptions { cues }).unwrap();
    assert_eq!(p.history().last().unwrap().label, "자막 가져오기");
    let seq = p.sequence().unwrap();
    assert_eq!(seq.caption_tracks()[1].name, "C2");
    let written = write_srt(&seq.caption_tracks()[1], rate);
    assert_eq!(
        written,
        "1\n00:00:01,000 --> 00:00:02,500\n첫 줄\n둘째 줄\n\n2\n00:00:03,000 --> 00:00:04,000\nSecond\n\n3\n00:00:05,000 --> 00:00:06,000\n번호 없음\n\n"
    );
    assert_eq!(
        p.apply(EditCommand::ImportCaptions { cues: Vec::new() }),
        Err(EditError::NoCaptions)
    );
    // 저장했다 열어도 남고, 새로 만드는 ID는 겹치지 않는다.
    let mut reopened = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(captions(&reopened), captions(&p));
    add(&mut reopened, 200).unwrap();
    let all = ids(&reopened);
    let mut unique = all.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), all.len());
}

#[test]
fn a_hidden_caption_track_does_not_show() {
    let mut p = loaded();
    add(&mut p, 0).unwrap();
    let seq = p.sequence().unwrap();
    assert_eq!(seq.captions_at(SeqFrame(10)).len(), 1);
    let c1 = seq.caption_tracks()[0].id;
    p.apply(EditCommand::Track {
        track: c1,
        change: TrackChange::Enable(false),
    })
    .unwrap();
    assert!(p.sequence().unwrap().captions_at(SeqFrame(10)).is_empty());
}

#[test]
fn burn_in_spans_and_range_srt_follow_the_export_range() {
    let mut p = loaded();
    // C1: [30, 120) 첫 자막, 가져온 C2: [90, 150) 위 자막.
    add(&mut p, 30).unwrap();
    p.apply(EditCommand::ImportCaptions {
        cues: vec![katarina_core::Cue {
            start: 90,
            end: 150,
            text: "위".into(),
        }],
    })
    .unwrap();
    let seq = p.sequence().unwrap();
    let spans: Vec<(i64, i64, Vec<String>)> = seq
        .caption_spans(SeqFrame(60), SeqFrame(300))
        .into_iter()
        .map(|(a, b, texts)| (a, b, texts.into_iter().map(|(t, _)| t).collect()))
        .collect();
    assert_eq!(
        spans,
        [
            (0, 30, vec!["새 자막".to_string()]),
            (30, 60, vec!["새 자막".to_string(), "위".to_string()]),
            (60, 90, vec!["위".to_string()]),
        ]
    );
    let srt = katarina_core::write_srt_range(&seq.caption_tracks()[0], fps30(), SeqFrame(60), SeqFrame(300));
    assert_eq!(srt, "1\n00:00:00,000 --> 00:00:02,000\n새 자막\n\n");
    // WebVTT: 머리글, 소수점은 마침표, 표시 글자는 바꿔 쓴다. 자막이 없는 범위는 빈 글이다.
    let vtt = katarina_core::write_vtt_range(&seq.caption_tracks()[1], fps30(), SeqFrame(60), SeqFrame(300));
    assert_eq!(vtt, "WEBVTT\n\n1\n00:00:01.000 --> 00:00:03.000\n위\n\n");
    let mut p = loaded();
    p.apply(EditCommand::ImportCaptions {
        cues: vec![katarina_core::Cue {
            start: 0,
            end: 15,
            text: "<A & B>".into(),
        }],
    })
    .unwrap();
    let track = &p.sequence().unwrap().caption_tracks()[0];
    assert_eq!(
        katarina_core::write_vtt_range(track, fps30(), SeqFrame(0), SeqFrame(30)),
        "WEBVTT\n\n1\n00:00:00.000 --> 00:00:00.500\n&lt;A &amp; B&gt;\n\n"
    );
    assert_eq!(
        katarina_core::write_vtt_range(track, fps30(), SeqFrame(20), SeqFrame(30)),
        ""
    );
}

#[test]
fn every_caption_track_is_hidden_and_shown_at_once() {
    let mut p = loaded();
    p.apply(EditCommand::AddCaptionTrack).unwrap();
    p.apply(EditCommand::AddCaptionTrack).unwrap();
    let shown = |p: &Project| -> Vec<bool> {
        p.sequence()
            .unwrap()
            .caption_tracks()
            .iter()
            .map(|t| t.visible)
            .collect()
    };
    assert_eq!(shown(&p), [true, true]);
    p.apply(EditCommand::ShowCaptionTracks { on: false }).unwrap();
    assert_eq!(shown(&p), [false, false]);
    assert_eq!(p.history().last().unwrap().label, "모든 자막 트랙 숨기기");
    assert_eq!(
        p.apply(EditCommand::ShowCaptionTracks { on: false }),
        Err(EditError::Unchanged)
    );
    p.apply(EditCommand::ShowCaptionTracks { on: true }).unwrap();
    assert_eq!(shown(&p), [true, true]);
}
