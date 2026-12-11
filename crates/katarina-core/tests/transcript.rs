//! 대본을 프로젝트에 넣고(받아쓰기) 저장하고, 대본으로 하는 편집(자막 만들기·추임새 제거·일시 정지 구간 제거)이
//! 되돌리기 한 단계인지.

use std::path::PathBuf;
use std::sync::Arc;

use katarina_core::transcript::{
    CaptionRules, FILLERS, Transcript, caption_blocks, filler_ranges, find_fillers, find_pauses,
};
use katarina_core::{
    AssetId, AudioStreamInfo, Cue, EditCommand, EditError, FrameRate, MediaInfo, MediaKind, Project, TICKS_PER_SECOND,
    Tick,
};

/// 10초 소리 파일 하나를 가져와 A1에 놓은 프로젝트(소리만 있는 원본의 시퀀스는 23.976fps).
fn loaded() -> Project {
    let info = MediaInfo {
        path: PathBuf::from("/media/인터뷰.wav"),
        kind: MediaKind::AudioOnly,
        frame_rate: FrameRate::new(25, 1).unwrap(),
        frame_count: 250,
        video: None,
        audio: Some(AudioStreamInfo {
            index: 0,
            codec: "pcm_s16le".into(),
            sample_rate: 48_000,
            channels: 1,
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

fn fixture() -> Arc<Transcript> {
    let mut t: Transcript = serde_json::from_str(include_str!("fixtures/interview.transcript.json")).unwrap();
    t.normalize();
    Arc::new(t)
}

fn asset(p: &Project) -> AssetId {
    p.assets()[0].id
}

fn transcribed() -> Project {
    let mut p = loaded();
    let id = asset(&p);
    p.apply(EditCommand::SetTranscripts {
        transcripts: vec![(id, fixture())],
    })
    .unwrap();
    p
}

#[test]
fn transcripts_are_one_step_saved_and_read_back() {
    let mut p = loaded();
    assert!(p.sequence_words().is_empty());
    // 프로젝트에 없는 원본에는 넣지 않는다.
    assert_eq!(
        p.apply(EditCommand::SetTranscripts {
            transcripts: vec![(AssetId(999), fixture())],
        }),
        Err(EditError::UnknownAsset(AssetId(999)))
    );
    let mut p = transcribed();
    assert_eq!(p.history().last().unwrap().label, "받아쓰기");
    assert_eq!(p.sequence_words().len(), 20);
    let back = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(back.transcript(asset(&back)), Some(fixture()));
    assert_eq!(back.sequence_words(), p.sequence_words());
    p.undo();
    assert!(p.transcript(asset(&p)).is_none());
    // 대본이 없던 때 저장한 파일에는 그 자리가 없다(옛 파일도 그대로 읽힌다).
    assert!(!p.to_json().contains("transcripts"));
}

#[test]
fn renaming_a_speaker_names_all_their_words_in_one_step() {
    let mut p = transcribed();
    let id = asset(&p);
    let speakers = |p: &Project| {
        let mut names: Vec<Option<String>> = p.sequence_words().into_iter().map(|w| w.speaker).collect();
        names.dedup();
        names
    };
    let name = |s: &str| Some(s.to_string());
    assert_eq!(speakers(&p), [name("Speaker 1"), name("Speaker 2")]);
    p.apply(EditCommand::RenameSpeaker {
        asset: id,
        speaker: 1,
        name: "  앤  ".into(),
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "화자 이름 바꾸기");
    assert_eq!(speakers(&p), [name("Speaker 1"), name("앤")]);
    // 프로젝트 파일에 남는다.
    let back = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(back.transcript(asset(&back)).unwrap().speakers[1].name, "앤");
    assert_eq!(speakers(&back), [name("Speaker 1"), name("앤")]);
    // 빈 이름, 같은 이름, 없는 화자는 바꾸지 않는다.
    for (speaker, name, error) in [
        (1, " ", EditError::EmptyName),
        (1, "앤", EditError::Unchanged),
        (2, "보", EditError::NothingSelected),
    ] {
        let rename = EditCommand::RenameSpeaker {
            asset: id,
            speaker,
            name: name.into(),
        };
        assert_eq!(p.apply(rename), Err(error));
    }
    let applied = |p: &Project| {
        p.history()
            .iter()
            .filter(|h| h.applied)
            .map(|h| h.label)
            .collect::<Vec<_>>()
    };
    assert_eq!(applied(&p).last(), Some(&"화자 이름 바꾸기"));
    p.undo();
    assert_eq!(speakers(&p), [name("Speaker 1"), name("Speaker 2")]);
    assert_eq!(applied(&p).last(), Some(&"받아쓰기"));
}

#[test]
fn captions_from_the_transcript_make_a_new_track_in_one_step() {
    let mut p = transcribed();
    let rate = p.sequence().unwrap().frame_rate();
    let cues: Vec<Cue> = caption_blocks(&p.sequence_words(), &CaptionRules::default(), rate)
        .into_iter()
        .map(|b| Cue {
            start: b.start.0,
            end: b.end.0,
            text: b.text,
        })
        .collect();
    p.apply(EditCommand::CaptionsFromTranscript { cues }).unwrap();
    let seq = p.sequence().unwrap();
    assert_eq!(seq.caption_tracks().len(), 1);
    let texts: Vec<&str> = seq.caption_tracks()[0]
        .captions()
        .iter()
        .map(|c| c.text.as_str())
        .collect();
    assert_eq!(texts[0], "Welcome to the show.");
    assert_eq!(texts.len(), 3);
    assert_eq!(p.history().last().unwrap().label, "대본으로 자막 만들기");
    p.undo();
    assert!(p.sequence().unwrap().caption_tracks().is_empty());
}

#[test]
fn removing_fillers_and_pauses_are_one_step_each() {
    let mut p = transcribed();
    let rate = p.sequence().unwrap().frame_rate();
    let full = p.duration();
    let words = p.sequence_words();
    let ranges = filler_ranges(&words, &find_fillers(&words, FILLERS), rate);
    p.apply(EditCommand::RemoveFillers { ranges }).unwrap();
    assert_eq!(p.history().last().unwrap().label, "추임새 제거");
    assert_eq!(p.sequence_words().len(), 18);
    assert!(p.duration() < full);

    let second = Tick(TICKS_PER_SECOND as i64);
    let keep = Tick(TICKS_PER_SECOND as i64 * 15 / 100);
    let ranges = find_pauses(&p.sequence_words(), second, keep, rate);
    assert_eq!(ranges.len(), 1);
    let before = p.duration();
    p.apply(EditCommand::RemovePauses { ranges }).unwrap();
    assert_eq!(p.history().last().unwrap().label, "일시 정지 구간 제거");
    assert!(p.duration() < before);
    p.undo();
    assert_eq!(p.duration(), before);
    p.undo();
    assert_eq!(p.duration(), full);
    assert_eq!(p.sequence_words().len(), 20);
    // 지울 구간이 없으면 아무것도 바뀌지 않는다.
    assert_eq!(
        p.apply(EditCommand::RemovePauses { ranges: Vec::new() }),
        Err(EditError::EmptyRange)
    );
}
