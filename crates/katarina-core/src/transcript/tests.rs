//! 대본을 시퀀스로 옮기는 규칙과 글로 하는 편집(FilmCraft `crates/edit/src/transcript/tests.rs`를 옮긴 것). 손으로
//! 만든 인터뷰 대본(`tests/fixtures/interview.transcript.json`: 10초, 화자 둘, "show." 뒤 2초 쉼, 추임새 "Um,"·
//! "uh", 구 "you know.")을 25fps 시퀀스에 놓는다.

use std::path::PathBuf;

use super::*;
use crate::edit::SourceRange;
use crate::model::{AudioStreamInfo, MediaInfo, MediaKind};
use crate::timeline::{Clip, OutputSettings};

const MEDIA: AssetId = AssetId(1);

fn r() -> FrameRate {
    FrameRate::new(25, 1).unwrap()
}

fn s(x: f64) -> Tick {
    Tick((x * TICKS_PER_SECOND as f64).round() as i64)
}

/// 25fps에서 `x`초의 프레임.
fn f(x: f64) -> SeqFrame {
    SeqFrame((x * 25.0).round() as i64)
}

fn fixture() -> Transcript {
    let mut t: Transcript =
        serde_json::from_str(include_str!("../../tests/fixtures/interview.transcript.json")).unwrap();
    t.normalize();
    t.check().unwrap();
    t
}

fn transcripts() -> Transcripts {
    let mut m = Transcripts::new();
    m.insert(MEDIA, Arc::new(fixture()));
    m
}

fn words(q: &Sequence) -> Vec<SeqWord> {
    let all = transcripts();
    sequence_words(q, &|id| all.get(&id).cloned())
}

fn media() -> MediaInfo {
    MediaInfo {
        path: PathBuf::from("/media/interview.wav"),
        kind: MediaKind::AudioOnly,
        frame_rate: r(),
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
    }
}

fn seq(ids: &mut Ids) -> Sequence {
    let output = OutputSettings {
        width: 320,
        height: 180,
        frame_rate: r(),
    };
    Sequence::new("s", output, 48_000, ids)
}

/// 원본 `src_in`초부터 `dur`초를 시퀀스 `start`초에 놓을 오디오 클립.
fn clip(q: &Sequence, ids: &mut Ids, start: f64, dur: f64, src_in: f64) -> Clip {
    let info = media();
    let source = SourceRange {
        asset: MEDIA,
        info: &info,
        source_in: s(src_in),
        frames: f(dur).0,
        channels: &[],
    };
    let track = q.audio_tracks()[0].id;
    q.new_clips(&source, f(start), (None, Some(track)), ids)
        .unwrap()
        .remove(0)
        .1
}

fn put(q: &mut Sequence, track: usize, clip: Clip) {
    q.audio[track].clips.push(clip);
    q.audio[track].clips.sort_by_key(|c| c.start);
}

fn texts(w: &[SeqWord]) -> Vec<&str> {
    w.iter().map(|w| w.text.as_str()).collect()
}

/// 원본 전체를 A1의 처음에 놓은 시퀀스.
fn whole(ids: &mut Ids) -> Sequence {
    let mut q = seq(ids);
    let c = clip(&q, ids, 0.0, 10.0, 0.0);
    put(&mut q, 0, c);
    q
}

#[test]
fn normalize_sorts_clamps_and_labels() {
    let w = |t: &str, a: i64, b: i64| Word::new(t, Tick(a), Tick(b));
    let mut t = Transcript {
        words: vec![w("b", 10, 30), w(" a ", 0, 15), w("", 40, 50), w("c", 35, 20)],
        ..Default::default()
    };
    t.words[0].speaker = Some(1);
    t.normalize();
    assert_eq!(texts_of(&t), ["a", "b", "c"]);
    assert_eq!(t.words[0].end, Tick(10));
    assert_eq!(t.words[2].end, Tick(35));
    assert_eq!(t.speakers.len(), 2);
    assert_eq!(t.speaker_name(&t.words[1]).as_deref(), Some("화자 2"));
    t.check().unwrap();
}

fn texts_of(t: &Transcript) -> Vec<&str> {
    t.words.iter().map(|w| w.text.as_str()).collect()
}

#[test]
fn a_huge_speaker_name_is_cut_at_a_character_boundary() {
    let name = "é".repeat(MAX_SPEAKER_NAME_BYTES);
    let mut t = Transcript {
        words: vec![Word::new("a", Tick(0), Tick(10))],
        speakers: vec![Speaker { name: name.clone() }],
        ..Default::default()
    };
    t.words[0].speaker = Some(0);
    let got = t.speaker_name(&t.words[0]).unwrap();
    assert_eq!(got.len(), MAX_SPEAKER_NAME_BYTES);
    assert!(name.starts_with(&got));
}

#[test]
fn a_hostile_speaker_index_does_not_size_the_label_table() {
    let mut t = Transcript {
        words: vec![Word::new("a", Tick(0), Tick(10)), Word::new("b", Tick(10), Tick(20))],
        ..Default::default()
    };
    t.words[0].speaker = Some(u32::MAX);
    t.words[1].speaker = Some(MAX_SPEAKERS - 1);
    t.normalize();
    assert_eq!(t.words[0].speaker, None);
    assert_eq!(t.speakers.len(), MAX_SPEAKERS as usize);
    t.check().unwrap();
}

#[test]
fn words_in_a_range_and_normalized_text() {
    let t = Transcript {
        words: vec![
            Word::new("Um,", Tick(0), Tick(10)),
            Word::new("Don't!", Tick(10), Tick(20)),
            Word::new("음…", Tick(25), Tick(30)),
        ],
        ..Default::default()
    };
    assert_eq!(t.words_in(Tick(5), Tick(24)), 0..2);
    assert_eq!(t.words_in(Tick(20), Tick(25)), 2..2);
    assert_eq!(t.words[0].normalized(), "um");
    assert_eq!(t.words[1].normalized(), "don't");
    assert_eq!(t.words[2].normalized(), "음");
    assert_eq!(t.text(), "Um, Don't! 음…");
}

#[test]
fn words_map_through_the_clip() {
    let mut ids = Ids::default();
    let mut q = seq(&mut ids);
    // 원본 3.5–6.5초를 시퀀스 2초에.
    let c = clip(&q, &mut ids, 2.0, 3.0, 3.5);
    let id = c.id;
    put(&mut q, 0, c);
    let w = words(&q);
    assert_eq!(texts(&w), ["Um,", "today", "we", "talk", "about", "rivers."]);
    assert_eq!(w[0].start, s(2.2));
    assert_eq!(w[0].end, s(2.5));
    assert_eq!(w[5].end, s(4.4));
    assert!(w.iter().all(|x| x.clip == id && x.asset == MEDIA && x.track == 0));
    assert_eq!(w[0].index, 4);
    assert_eq!(w[0].speaker.as_deref(), Some("Speaker 1"));
}

#[test]
fn a_cut_word_is_kept_by_its_midpoint_and_clamped() {
    let mut ids = Ids::default();
    let mut q = seq(&mut ids);
    // "show."(1.20–1.70, 가운데 1.45) 안에서 자른 클립: 원본 1.4초부터.
    let c = clip(&q, &mut ids, 0.0, 1.0, 1.4);
    put(&mut q, 0, c);
    let w = words(&q);
    assert_eq!(texts(&w), ["show."]);
    assert_eq!(w[0].start, Tick(0));
    assert_eq!(w[0].end, s(0.3));
}

#[test]
fn speed_scales_word_times() {
    let mut ids = Ids::default();
    let mut q = seq(&mut ids);
    let mut c = clip(&q, &mut ids, 0.0, 5.0, 0.0);
    c.pace.speed = 20_000;
    put(&mut q, 0, c);
    let w = words(&q);
    assert_eq!(w.len(), 20);
    assert_eq!((w[3].start, w[3].end), (s(0.6), s(0.85)));
}

#[test]
fn duplicate_tracks_read_once_and_disabled_or_reversed_clips_are_silent() {
    let mut ids = Ids::default();
    let mut q = whole(&mut ids);
    let c = clip(&q, &mut ids, 0.0, 10.0, 0.0);
    put(&mut q, 1, c);
    let w = words(&q);
    assert_eq!(w.len(), 20);
    assert!(w.iter().all(|x| x.track == 0));
    q.audio[0].clips[0].disabled = true;
    let w = words(&q);
    assert_eq!(w.len(), 20);
    assert!(w.iter().all(|x| x.track == 1));
    q.audio[1].clips[0].pace.reverse = true;
    assert!(words(&q).is_empty());
    // 프레임 고정도 말을 내지 않는다.
    q.audio[1].clips[0].pace.reverse = false;
    q.audio[1].clips[0].pace.hold = Some(s(1.0));
    assert!(words(&q).is_empty());
}

#[test]
fn two_clips_of_the_same_media_repeat_words_in_edit_order() {
    let mut ids = Ids::default();
    let mut q = seq(&mut ids);
    // "rivers."를 두 번: 원본 5.3–5.9를 0초와 1초에.
    let a = clip(&q, &mut ids, 0.0, 1.0, 5.2);
    let b = clip(&q, &mut ids, 1.0, 1.0, 5.2);
    let second = b.id;
    put(&mut q, 0, a);
    put(&mut q, 0, b);
    let w = words(&q);
    assert_eq!(texts(&w), ["rivers.", "rivers."]);
    assert_eq!(w[1].start, s(1.1));
    assert_eq!(w[1].clip, second);
}

#[test]
fn search_word_at_and_paragraphs() {
    let mut ids = Ids::default();
    let w = words(&whole(&mut ids));
    assert_eq!(search(&w, "rivers"), vec![9..10, 17..18]);
    assert_eq!(search(&w, "YOU kn"), vec![18..20]);
    assert_eq!(search(&w, "talk about"), vec![7..9]);
    assert!(search(&w, "  ").is_empty());
    assert_eq!(word_at(&w, s(4.2)), Some(5));
    assert_eq!(word_at(&w, s(2.5)), None); // 쉬는 동안
    assert_eq!(word_at(&w, s(0.1)), None);
    // "show." 뒤 1.5초 이상 쉼, "Thanks" 앞에서 화자가 바뀐다.
    assert_eq!(paragraphs(&w, s(1.5)), vec![0..4, 4..10, 10..20]);
}

#[test]
fn word_ranges_snap_outward() {
    let mut ids = Ids::default();
    let w = words(&whole(&mut ids));
    // "Welcome to the show." 0.50–1.70 → 프레임 12..43(0.48–1.72).
    assert_eq!(word_range(&w, 3, 0, r()), Some((f(0.48), f(1.72))));
    assert!(word_range(&w, 0, 99, r()).is_none());
}

#[test]
fn extracting_text_closes_the_gap() {
    let mut ids = Ids::default();
    let mut q = whole(&mut ids);
    let w = words(&q);
    let (a, b) = word_range(&w, 0, 3, r()).unwrap();
    let tracks: Vec<TrackId> = q.tracks().map(|t| t.id).collect();
    q.extract_on(&tracks, a, b, &mut ids).unwrap();
    assert!(q.is_well_formed());
    let w2 = words(&q);
    assert_eq!(w2.len(), 16);
    assert_eq!(w2[0].text, "Um,");
    assert_eq!(w2[0].start, Tick(s(3.70).0 - r().frame_to_tick(b.0 - a.0).0));
}

#[test]
fn pauses_are_found_and_removed_in_one_pass() {
    let mut ids = Ids::default();
    let mut q = whole(&mut ids);
    let w = words(&q);
    // 1초 이상은 "show." 뒤의 2초뿐이고, 양쪽에 0.1초를 남긴다.
    let p = find_pauses(&w, s(1.0), s(0.1), r());
    assert_eq!(p, vec![(f(1.80), f(3.60))]);
    // 0.4초면 5.90→6.40과 7.60→8.00도 찾는다.
    let p2 = find_pauses(&w, s(0.4), s(0.1), r());
    assert_eq!(p2.len(), 3);
    let removed = ripple_delete_ranges(&mut q, &p2, &mut ids).unwrap();
    assert!(q.is_well_formed());
    // 뒤 구간부터 지운다.
    assert!(removed.windows(2).all(|x| x[0].start > x[1].start));
    let total: i64 = removed.iter().map(|x| x.len).sum();
    assert_eq!(total, p2.iter().map(|x| x.1.0 - x.0.0).sum::<i64>());
    let w2 = words(&q);
    assert_eq!(texts(&w2), texts(&w));
    // 긴 쉼은 이제 0.2초다.
    assert_eq!(w2[4].start.0 - w2[3].end.0, s(0.2).0);
    assert_eq!(w2.last().unwrap().end, Tick(s(10.0).0 - r().frame_to_tick(total).0));
    assert!(find_pauses(&w2, s(0.4), s(0.1), r()).is_empty());
}

#[test]
fn fillers_are_found_with_phrases_and_removed() {
    let mut ids = Ids::default();
    let mut q = whole(&mut ids);
    let w = words(&q);
    let hits = find_fillers(&w, FILLERS);
    assert_eq!(hits, vec![4..5, 15..16]);
    let mut more = FILLERS.to_vec();
    more.push("You know");
    more.push("you");
    assert_eq!(find_fillers(&w, &more), vec![4..5, 15..16, 18..20]);
    let ranges = filler_ranges(&w, &hits, r());
    // "Um," 3.70–4.00 → 가까운 프레임 3.68–4.00, "uh" 8.20–8.50 → 8.20–8.48.
    assert_eq!(ranges, vec![(f(3.68), f(4.00)), (f(8.20), f(8.48))]);
    ripple_delete_ranges(&mut q, &ranges, &mut ids).unwrap();
    assert!(q.is_well_formed());
    let w2 = words(&q);
    assert_eq!(w2.len(), 18);
    assert!(find_fillers(&w2, FILLERS).is_empty());
    assert_eq!(q.audio[0].clips.len(), 3);
}

#[test]
fn korean_fillers_and_words_that_only_sometimes_are() {
    let t = |text: &str, i: i64| SeqWord {
        text: text.into(),
        start: Tick(i),
        end: Tick(i + 1),
        clip: ClipId(1),
        asset: MEDIA,
        index: i as usize,
        track: 0,
        speaker: None,
    };
    let w: Vec<SeqWord> = ["음,", "그", "이제", "어…", "좋아요.", "진짜"]
        .iter()
        .enumerate()
        .map(|(i, x)| t(x, i as i64))
        .collect();
    assert_eq!(find_fillers(&w, FILLERS), vec![0..1, 3..4]);
    assert_eq!(find_fillers(&w, MAYBE_FILLERS), vec![1..2, 2..3, 5..6]);
}

#[test]
fn nothing_to_remove_is_an_error_and_locked_tracks_stay() {
    let mut ids = Ids::default();
    let mut q = whole(&mut ids);
    assert_eq!(ripple_delete_ranges(&mut q, &[], &mut ids), Err(EditError::EmptyRange));
    let c = clip(&q, &mut ids, 0.0, 10.0, 0.0);
    put(&mut q, 1, c);
    q.audio[1].locked = true;
    ripple_delete_ranges(&mut q, &[(f(1.0), f(2.0))], &mut ids).unwrap();
    assert_eq!(q.audio[0].clips.iter().map(|c| c.frames).sum::<i64>(), 225);
    assert_eq!(q.audio[1].clips[0].frames, 250);
}

#[test]
fn merge_ranges_joins_overlaps() {
    let m = merge_ranges(vec![
        (f(5.0), f(6.0)),
        (f(1.0), f(2.0)),
        (f(1.5), f(3.0)),
        (f(3.0), f(4.0)),
    ]);
    assert_eq!(m, vec![(f(1.0), f(4.0)), (f(5.0), f(6.0))]);
}

fn check_blocks(b: &[CaptionBlock], rules: &CaptionRules) {
    for (i, x) in b.iter().enumerate() {
        assert!(x.end > x.start, "{x:?}");
        let lines: Vec<&str> = x.text.lines().collect();
        assert!(lines.len() <= rules.lines, "{x:?}");
        assert!(lines.iter().all(|l| l.chars().count() <= rules.max_chars), "{x:?}");
        if i > 0 {
            assert!(
                x.start.0 >= b[i - 1].end.0 + rules.gap_frames,
                "{:?} overlaps {:?}",
                b[i - 1],
                x
            );
        }
    }
}

#[test]
fn captions_follow_line_length_speaker_and_pause_rules() {
    let mut ids = Ids::default();
    let w = words(&whole(&mut ids));
    let rules = CaptionRules::default();
    let b = caption_blocks(&w, &rules, r());
    check_blocks(&b, &rules);
    assert_eq!(
        b.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(),
        [
            "Welcome to the show.",
            "Um, today we talk about rivers.",
            "Thanks for having me. I uh love rivers,\nyou know."
        ]
    );
    assert_eq!((b[0].start, b[0].end), (f(0.48), f(1.72)));
    assert_eq!(b[2].speaker.as_deref(), Some("Speaker 2"));
    assert_eq!(b[2].words, 10..20);

    // 한 줄 20자, 자막 사이 2프레임, 가장 짧게 3초.
    let tight = CaptionRules {
        max_chars: 20,
        lines: 1,
        gap_frames: 2,
        min_duration: s(3.0),
        ..Default::default()
    };
    let b = caption_blocks(&w, &tight, r());
    check_blocks(&b, &tight);
    assert!(b.len() >= 5);
    // 첫 자막은 3초로 늘어난다("Um," 앞에 자리가 있다).
    assert_eq!(b[0].end.0 - b[0].start.0, 75);
    // 모든 낱말이 차례대로 한 번씩 보인다.
    let all: Vec<usize> = b.iter().flat_map(|x| x.words.clone()).collect();
    assert_eq!(all, (0..20).collect::<Vec<_>>());
}

fn sw(text: &str, i: usize) -> SeqWord {
    SeqWord {
        text: text.into(),
        start: Tick(i as i64),
        end: Tick(i as i64 + 1),
        clip: ClipId(1),
        asset: MEDIA,
        index: i,
        track: 0,
        speaker: None,
    }
}

#[test]
fn captions_never_overlap_with_dense_words() {
    // 한 프레임짜리 낱말 30개가 붙어 있다.
    let words: Vec<SeqWord> = (0..30)
        .map(|i| SeqWord {
            start: r().frame_to_tick(i),
            end: r().frame_to_tick(i + 1),
            speaker: Some(if i % 3 == 0 { "A" } else { "B" }.into()),
            ..sw(&format!("w{i}."), i as usize)
        })
        .collect();
    let rules = CaptionRules {
        gap_frames: 1,
        ..Default::default()
    };
    let b = caption_blocks(&words, &rules, r());
    check_blocks(&b, &rules);
}

/// 위 트랙이 덮는 구간은 정렬된 겹치지 않는 구간으로 합쳐지고, 만든 구간들과 같은 답을 한다.
#[test]
fn coverage_merges_ranges_and_matches_a_linear_scan() {
    let r = |a: i64, b: i64| (Tick(a), Tick(b));
    let ranges = [
        r(10, 20),
        r(15, 30),
        r(30, 35),
        r(50, 60),
        r(70, 70),
        r(90, 80),
        r(-5, 0),
    ];
    let mut c = Coverage::default();
    c.add(ranges[..3].to_vec());
    c.add(ranges[3..].to_vec());
    assert_eq!(c.0, vec![r(-5, 0), r(10, 35), r(50, 60)]);
    for t in -10..100 {
        let linear = ranges.iter().any(|x| x.0.0 <= t && t < x.1.0);
        assert_eq!(c.contains(Tick(t)), linear, "t = {t}");
    }
}

/// 곧이곧대로 찾기: 자리마다 처음부터 맞춰 본다.
fn naive_search(words: &[SeqWord], query: &str) -> Vec<Range<usize>> {
    let q: Vec<String> = query
        .split_whitespace()
        .map(normalize_word)
        .filter(|s| !s.is_empty())
        .collect();
    let norm: Vec<String> = words.iter().map(SeqWord::normalized).collect();
    let mut out = Vec::new();
    for i in 0..norm.len().saturating_sub(q.len().saturating_sub(1)) {
        let matched = q.iter().enumerate().all(|(k, qw)| {
            if k + 1 == q.len() {
                norm[i + k].starts_with(qw.as_str())
            } else {
                norm[i + k] == *qw
            }
        });
        if !q.is_empty() && matched {
            out.push(i..i + q.len());
        }
    }
    out
}

#[test]
fn phrase_search_matches_the_plain_search_on_repeated_words() {
    let mut x = 12345u32;
    let mut next = || {
        x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (x >> 16) as usize
    };
    for _ in 0..300 {
        let words: Vec<SeqWord> = (0..(next() % 30))
            .map(|i| sw(["a", "ab", "b"][next() % 3], i))
            .collect();
        let query: Vec<&str> = (0..(1 + next() % 5)).map(|_| ["a", "ab", "b"][next() % 3]).collect();
        let query = query.join(" ");
        assert_eq!(search(&words, &query), naive_search(&words, &query), "{query:?}");
    }
}

#[test]
fn a_long_repeated_prefix_does_not_make_search_quadratic() {
    let words: Vec<SeqWord> = (0..20_000).map(|i| sw("a", i)).collect();
    let query = format!("{}b", "a ".repeat(5_000));
    assert!(search(&words, &query).is_empty());
}
