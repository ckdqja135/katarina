//! 쇼츠 ▸ 세로 쇼츠 만들기: 원본 구간으로 9:16 시퀀스를 만들어 자동 리프레임을 걸고, 대본이 있으면 세로 화면에
//! 맞춘 자막도 넣는다.

use std::path::PathBuf;
use std::sync::Arc;

use katarina_core::transcript::{Transcript, Word};
use katarina_core::{
    AssetId, AudioStreamInfo, CaptionAnchor, CaptionStyle, EditCommand, EditError, FrameRate, FxKind, MediaInfo,
    MediaKind, Project, SHORTS_SIZE, SeqFrame, TICKS_PER_SECOND, Tick, VideoStreamInfo,
};

fn fps30() -> FrameRate {
    FrameRate::new(30, 1).unwrap()
}

/// 2분(3600프레임) 가로 영상 "강연"을 가져온 프로젝트. `audio`면 소리도 있다.
fn loaded(audio: bool) -> Project {
    let info = MediaInfo {
        path: PathBuf::from("/videos/강연.mp4"),
        kind: MediaKind::Movie,
        frame_rate: fps30(),
        frame_count: 3600,
        video: Some(VideoStreamInfo {
            hdr: None,
            interlaced: false,
            pixel_aspect: None,
            index: 0,
            codec: "h264".into(),
            width: 1920,
            height: 1080,
            pix_fmt: "yuv420p".into(),
            color_space: None,
        }),
        audio: audio.then(|| AudioStreamInfo {
            index: 1,
            codec: "aac".into(),
            sample_rate: 44_100,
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

fn seconds(s: f64) -> Tick {
    Tick((s * katarina_core::TICKS_PER_SECOND as f64) as i64)
}

#[test]
fn a_vertical_short_is_made_from_a_range_of_the_source() {
    let mut p = loaded(true);
    let asset = p.assets()[0].id;
    let before = p.sequences().count();
    p.apply(EditCommand::ShortsDraft {
        asset,
        start: seconds(40.0),
        end: seconds(70.5),
        captions: false,
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "세로 쇼츠 만들기");
    assert_eq!(p.sequences().count(), before + 1);

    // 새 시퀀스를 보고 있다: 1080×1920, 원본의 프레임·샘플 레이트, 이름은 "원본 쇼츠 1".
    let seq = p.sequence().unwrap();
    assert_eq!(seq.name, "강연.mp4 쇼츠 1");
    let output = seq.output();
    assert_eq!((output.width, output.height), SHORTS_SIZE);
    assert_eq!(output.frame_rate, fps30());
    assert_eq!(seq.sample_rate(), 44_100);
    assert_eq!(p.playhead(), SeqFrame(0));

    // 원본의 40~70.5초가 V1과 A1의 0에 놓이고, 영상 클립에만 자동 리프레임이 걸려 골라져 있다.
    let video = &seq.video_tracks()[0].clips()[0];
    assert_eq!((video.start.0, video.end().0), (0, 915));
    assert_eq!(video.source_in, fps30().frame_to_tick(1200));
    assert_eq!(
        video.fx.iter().map(|f| f.kind).collect::<Vec<_>>(),
        [FxKind::AutoReframe]
    );
    assert_eq!(video.fx[0].value(4), 0, "the target is the sequence frame");
    let sound = &seq.audio_tracks()[0].clips()[0];
    assert_eq!((sound.start.0, sound.end().0), (0, 915));
    assert!(sound.fx.iter().all(|f| f.kind != FxKind::AutoReframe));
    assert_eq!(p.selection(), [video.id]);

    // 한 번에 되돌린다.
    p.undo();
    assert_eq!(p.sequences().count(), before);
}

#[test]
fn shorts_get_the_next_free_number_and_ranges_are_checked() {
    let mut p = loaded(false);
    let asset = p.assets()[0].id;
    for _ in 0..2 {
        p.apply(EditCommand::ShortsDraft {
            asset,
            start: seconds(0.0),
            end: seconds(20.0),
            captions: false,
        })
        .unwrap();
    }
    assert_eq!(p.sequence().unwrap().name, "강연.mp4 쇼츠 2");
    // 소리가 없는 원본은 영상만 놓는다.
    assert!(
        p.sequence()
            .unwrap()
            .audio_tracks()
            .iter()
            .all(|t| t.clips().is_empty())
    );

    // 원본 끝을 넘는 구간은 끝에서 자르고, 빈 구간이나 없는 항목은 받지 않는다.
    p.apply(EditCommand::ShortsDraft {
        asset,
        start: seconds(110.0),
        end: seconds(200.0),
        captions: false,
    })
    .unwrap();
    let clip = &p.sequence().unwrap().video_tracks()[0].clips()[0];
    assert_eq!(clip.end().0 - clip.start.0, 300);
    let empty = EditCommand::ShortsDraft {
        asset,
        start: seconds(30.0),
        end: seconds(30.0),
        captions: false,
    };
    assert_eq!(p.apply(empty), Err(EditError::EmptyRange));
    let sequence = p.sequence().unwrap().id();
    let nested = EditCommand::ShortsDraft {
        asset: sequence,
        start: seconds(0.0),
        end: seconds(5.0),
        captions: false,
    };
    assert_eq!(p.apply(nested), Err(EditError::UnknownAsset(sequence)));
}

/// 원본 시각 `ms`(밀리초).
fn ms(ms: i64) -> Tick {
    Tick(ms * (TICKS_PER_SECOND / 1000) as i64)
}

/// 원본 `asset`에 (낱말, 시작 ms, 끝 ms)들의 대본을 넣는다.
fn transcribe(p: &mut Project, asset: AssetId, words: &[(&str, i64, i64)]) {
    let words = words.iter().map(|&(w, a, b)| Word::new(w, ms(a), ms(b))).collect();
    let transcript = Transcript {
        language: "ko".into(),
        words,
        ..Transcript::default()
    };
    p.apply(EditCommand::SetTranscripts {
        transcripts: vec![(asset, Arc::new(transcript))],
    })
    .unwrap();
}

/// 보는 시퀀스의 자막들(시작, 끝, 글).
fn cues(p: &Project) -> Vec<(i64, i64, String)> {
    p.sequence()
        .unwrap()
        .caption_tracks()
        .iter()
        .flat_map(|t| t.captions())
        .map(|c| (c.start.0, c.end().0, c.text.clone()))
        .collect()
}

fn short(p: &mut Project, (start, end): (Tick, Tick), captions: bool) {
    let asset = p.assets()[0].id;
    p.apply(EditCommand::ShortsDraft {
        asset,
        start,
        end,
        captions,
    })
    .unwrap();
}

/// 40~70.5초 구간의 가장자리에 걸친 낱말("시작은", "끝")과 구간 밖 낱말("앞말", "뒷말")이 있는 한국어 대본.
const KOREAN: &[(&str, i64, i64)] = &[
    ("앞말", 38_000, 39_000),
    ("시작은", 39_800, 40_600),
    ("안녕하세요", 40_700, 41_300),
    ("여러분.", 41_400, 42_000),
    ("오늘은", 43_000, 43_400),
    ("쇼츠를", 43_500, 43_900),
    ("만들어", 44_000, 44_400),
    ("보겠습니다", 44_500, 44_900),
    ("정말", 45_000, 45_400),
    ("쉽고", 45_500, 45_900),
    ("빠르게", 46_000, 46_400),
    ("만들", 46_500, 46_900),
    ("수", 47_000, 47_400),
    ("있어요", 47_500, 47_900),
    ("끝", 70_000, 70_800),
    ("뒷말", 71_000, 72_000),
];

#[test]
fn a_short_gets_vertical_captions_from_the_transcript_of_its_range() {
    let mut p = loaded(true);
    let asset = p.assets()[0].id;
    transcribe(&mut p, asset, KOREAN);
    let before = p.sequences().count();
    short(&mut p, (ms(40_000), ms(70_500)), true);
    assert_eq!(p.history().last().unwrap().label, "세로 쇼츠 만들기");

    // 구간 밖 낱말은 없고, 가장자리에 걸친 낱말은 구간 안으로 잘려 시퀀스 시각(30fps 프레임)에 놓인다. 한 줄은
    // 7자까지, 두 줄까지: "시작은 안녕하세요"는 9자라 두 줄이 되고, "여러분."은 세 번째 줄이라 다음 자막이 된다.
    // 0.5초 넘게 쉬면 새 자막이다. 짧은 자막은 1초까지 늘지만 다음 자막을 덮지 않고, 마지막 "끝"은 영상
    // 끝(915)에서 잘린다.
    assert_eq!(
        cues(&p),
        [
            (0, 39, "시작은\n안녕하세요".to_string()),
            (42, 72, "여러분.".to_string()),
            (90, 132, "오늘은 쇼츠를\n만들어".to_string()),
            (135, 177, "보겠습니다\n정말 쉽고".to_string()),
            (180, 237, "빠르게 만들\n수 있어요".to_string()),
            (900, 915, "끝".to_string()),
        ]
    );
    let seq = p.sequence().unwrap();
    assert_eq!(seq.duration(), 915, "captions do not lengthen the short");

    // 세로 화면에 맞춘 스타일: 기본보다 큰 굵은 글자에 외곽선, 아래 가운데에 두되 아래 20 %는 비운다.
    let tracks = seq.caption_tracks();
    assert_eq!(tracks.len(), 1);
    let style = &tracks[0].style;
    assert_eq!(style.font_style, "Bold");
    assert!(style.size > CaptionStyle::default().size, "{style:?}");
    assert!(style.outline > 0 && !style.background, "{style:?}");
    assert_eq!(style.anchor, CaptionAnchor::Bottom);
    assert!(style.margin >= 200, "{style:?}");

    // 한 번에 되돌린다: 시퀀스와 자막이 함께 사라진다.
    p.undo();
    assert_eq!(p.sequences().count(), before);
    assert!(p.sequences().all(|s| s.caption_tracks().is_empty()));

    // 가운데가 구간 밖인 낱말은 빠진다: 40.3초부터면 "시작은"(39.8~40.6초)이 없다.
    short(&mut p, (ms(40_300), ms(43_000)), true);
    assert_eq!(cues(&p), [(12, 51, "안녕하세요\n여러분.".to_string())]);
}

#[test]
fn latin_lines_are_longer_and_captions_last_at_most_three_seconds() {
    let mut p = loaded(true);
    let asset = p.assets()[0].id;
    // 천천히 말한 영어: 낱말마다 0.8초, 사이 0.2초.
    let text = "This is how you make a short video with captions that people can read";
    let words: Vec<(&str, i64, i64)> = text
        .split(' ')
        .enumerate()
        .map(|(i, w)| (w, 10_000 + i as i64 * 1000, 10_800 + i as i64 * 1000))
        .collect();
    transcribe(&mut p, asset, &words);
    short(&mut p, (ms(10_000), ms(40_000)), true);
    let cues = cues(&p);
    // 한 줄 14자, 두 줄까지, 3초(90프레임)까지.
    let lines: Vec<&str> = cues.iter().flat_map(|c| c.2.lines()).collect();
    assert!(lines.iter().all(|l| l.chars().count() <= 14), "{cues:?}");
    assert!(lines.iter().any(|l| l.chars().count() > 8), "{cues:?}");
    assert!(cues.iter().all(|c| c.2.lines().count() <= 2), "{cues:?}");
    assert!(cues.iter().all(|c| c.1 - c.0 <= 90), "{cues:?}");
    let all: Vec<&str> = cues.iter().flat_map(|c| c.2.split_whitespace()).collect();
    assert_eq!(all.join(" "), text);
}

#[test]
fn no_captions_without_a_transcript_or_when_turned_off() {
    let mut p = loaded(true);
    short(&mut p, (ms(40_000), ms(70_500)), true);
    assert!(p.sequence().unwrap().caption_tracks().is_empty());

    let asset = p.assets()[0].id;
    transcribe(&mut p, asset, KOREAN);
    short(&mut p, (ms(40_000), ms(70_500)), false);
    assert!(p.sequence().unwrap().caption_tracks().is_empty());
    // 구간에 낱말이 없으면 빈 자막 트랙도 만들지 않는다.
    short(&mut p, (ms(50_000), ms(60_000)), true);
    assert!(p.sequence().unwrap().caption_tracks().is_empty());
}
