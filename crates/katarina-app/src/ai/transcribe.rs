//! 받아쓰기 요청과 응답.
//!
//! - OpenAI: `POST https://api.openai.com/v1/audio/transcriptions`, multipart(`file`, `model`,
//!   `response_format=verbose_json`, `timestamp_granularities[]=word`·`segment`, `language`). 응답은
//!   `{text, language, duration, words: [{word, start, end}], segments: [{start, end, text}]}`(초).
//! - OpenRouter: `POST https://openrouter.ai/api/v1/audio/transcriptions`, 같은 칸(모델은 `openai/whisper-large-v3`
//!   등). 응답의 낱말에는 `type`이 있을 수 있고 `audio_event`(웃음 등)는 낱말이 아니다.
//!
//! 화자 구분:
//!
//! - OpenRouter: 같은 요청에 `diarize=true`. 낱말마다 화자 번호 `speaker`(정수)가, 서비스에 따라 이름표
//!   `speaker_label`(`"speaker_0"`)도 붙는다. 낱말에 없고 덩어리에만 있으면 낱말 가운데를 품은 덩어리의 화자다.
//!   화자 구분을 못 하는 모델이면 OpenRouter가 HTTP 400으로 받지 않는다.
//! - OpenAI: 화자 구분 모델(`gpt-4o-transcribe-diarize`)에 `response_format=diarized_json`,
//!   `chunking_strategy=auto`(30초가 넘는 소리에 필요). 이 모델은 `timestamp_granularities`를 받지 않고, 응답은
//!   `{text, duration, segments: [{type, id, start, end, text, speaker: "A"}]}`로 낱말 시각이 없다.
//!
//! 낱말 시각이 없고 문장 덩어리(segment)만 오면 덩어리의 낱말을 그 구간에 글자 수만큼 나눠 놓는다.
//!
//! 화자 이름표는 조각마다 따로 붙으므로 [`Joined`]가 겹쳐 보낸 구간으로 조각들의 화자를 맞춘다.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use katarina_core::transcript::Word;
use katarina_core::{TICKS_PER_SECOND, Tick};
use serde::Deserialize;
use serde_json::Value;

use super::{Body, Part, Provider, Request};

/// 조각 하나를 받아쓰는 데 기다리는 가장 긴 시간.
const TIMEOUT: Duration = Duration::from_secs(600);

/// `chunk`(FLAC)를 받아쓰는 요청. `language`가 비면 서비스가 알아낸다. `diarize`면 화자를 구분해 달라고 한다.
pub fn request(provider: Provider, key: &str, model: &str, language: &str, chunk: &Path, diarize: bool) -> Request {
    let url = match provider {
        Provider::OpenRouter => "https://openrouter.ai/api/v1/audio/transcriptions",
        Provider::OpenAi | Provider::Claude => "https://api.openai.com/v1/audio/transcriptions",
    };
    let text = |name: &str, value: &str| Part::Text {
        name: name.into(),
        value: value.into(),
    };
    let mut parts = vec![
        Part::File {
            name: "file".into(),
            path: chunk.to_path_buf(),
            mime: "audio/flac".into(),
        },
        text("model", model),
    ];
    if diarize && provider != Provider::OpenRouter {
        parts.push(text("response_format", "diarized_json"));
        parts.push(text("chunking_strategy", "auto"));
    } else {
        parts.push(text("response_format", "verbose_json"));
        parts.push(text("timestamp_granularities[]", "word"));
        parts.push(text("timestamp_granularities[]", "segment"));
        if diarize {
            parts.push(text("diarize", "true"));
        }
    }
    if !language.is_empty() {
        parts.push(text("language", language));
    }
    Request {
        url: url.into(),
        headers: vec![("Authorization".into(), format!("Bearer {key}"))],
        body: Body::Form(parts),
        timeout: TIMEOUT,
    }
}

#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    words: Option<Vec<AnswerWord>>,
    #[serde(default)]
    segments: Option<Vec<Segment>>,
}

#[derive(Deserialize)]
struct AnswerWord {
    word: String,
    start: f64,
    end: f64,
    #[serde(default, rename = "type")]
    kind: Option<String>,
    /// 화자: OpenRouter는 번호(정수), OpenAI는 이름표(`"A"`).
    #[serde(default)]
    speaker: Option<Value>,
    #[serde(default)]
    speaker_label: Option<String>,
}

#[derive(Deserialize)]
struct Segment {
    start: f64,
    end: f64,
    text: String,
    #[serde(default)]
    speaker: Option<Value>,
    #[serde(default)]
    speaker_label: Option<String>,
}

/// 서비스가 붙인 화자 이름표(번호는 글로 바꾼다).
fn label(speaker: &Option<Value>, label: &Option<String>) -> Option<String> {
    match speaker {
        Some(Value::Number(n)) => Some(format!("#{n}")),
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        _ => label.clone().filter(|l| !l.is_empty()),
    }
}

/// 조각 안의 화자 이름표 → 처음 나온 차례(0부터).
#[derive(Default)]
struct Labels(Vec<String>);

impl Labels {
    fn index(&mut self, label: Option<String>) -> Option<u32> {
        let label = label?;
        let i = match self.0.iter().position(|l| *l == label) {
            Some(i) => i,
            None => {
                self.0.push(label);
                self.0.len() - 1
            }
        };
        u32::try_from(i).ok()
    }
}

/// 받아쓴 조각.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heard {
    /// 원본 시각의 낱말. 화자를 구분했으면 `speaker`는 이 조각 안에서 그 화자가 처음 나온 차례(0부터)다.
    pub words: Vec<Word>,
    /// 서비스가 알려 준 언어(있으면).
    pub language: Option<String>,
    /// 낱말 시각이 없어 문장 덩어리의 시각을 나눠 놓았다.
    pub spread: bool,
}

/// 초 → 틱.
pub fn ticks(seconds: f64) -> Tick {
    Tick((seconds.max(0.0) * TICKS_PER_SECOND as f64).round() as i64)
}

/// 응답을 읽는다. 낱말 시각에 조각이 시작하는 원본 시각 `offset`(초)을 더한다. `speakers`면 서비스가 붙인
/// 화자를 읽는다(아니면 화자는 없다).
pub fn parse(body: &[u8], offset: f64, speakers: bool) -> Result<Heard, String> {
    let answer: Answer = serde_json::from_slice(body).map_err(|e| format!("not a transcription: {e}"))?;
    let at = |s: f64| ticks(offset + if s.is_finite() { s } else { 0.0 });
    let segments = answer.segments.unwrap_or_default();
    let mut labels = Labels::default();
    // 낱말에 화자가 없으면 낱말 가운데를 품은 덩어리의 화자.
    let segment_label = |mid: f64| {
        segments
            .iter()
            .find(|s| s.start <= mid && mid < s.end)
            .and_then(|s| label(&s.speaker, &s.speaker_label))
    };
    let mut words: Vec<Word> = Vec::new();
    for w in answer.words.unwrap_or_default() {
        if w.kind.as_deref().is_some_and(|k| k != "word") || w.word.trim().is_empty() {
            continue;
        }
        let mut word = Word::new(w.word.trim(), at(w.start), at(w.end));
        if speakers {
            let found = label(&w.speaker, &w.speaker_label).or_else(|| segment_label((w.start + w.end) / 2.0));
            word.speaker = labels.index(found);
        }
        words.push(word);
    }
    if !words.is_empty() {
        return Ok(Heard {
            words,
            language: answer.language,
            spread: false,
        });
    }
    let mut spread = Vec::new();
    for seg in &segments {
        let speaker = if speakers {
            labels.index(label(&seg.speaker, &seg.speaker_label))
        } else {
            None
        };
        let tokens: Vec<&str> = seg.text.split_whitespace().collect();
        let (a, b) = (at(seg.start), at(seg.end.max(seg.start)));
        // 낱말마다 글자 수(+ 띄어쓰기 하나)만큼의 시간.
        let weights: Vec<i64> = tokens.iter().map(|t| t.chars().count() as i64 + 1).collect();
        let total: i64 = weights.iter().sum::<i64>().max(1);
        let span = i128::from(b.0 - a.0);
        let mut used = 0i64;
        for (t, w) in tokens.iter().zip(&weights) {
            let start = a.0 + (span * i128::from(used) / i128::from(total)) as i64;
            used += w;
            let end = a.0 + (span * i128::from(used) / i128::from(total)) as i64;
            let mut word = Word::new(*t, Tick(start), Tick(end));
            word.speaker = speaker;
            spread.push(word);
        }
    }
    Ok(Heard {
        spread: !spread.is_empty(),
        words: spread,
        language: answer.language,
    })
}

/// 조각마다 받아쓴 낱말을 원본 하나의 낱말로 잇는다.
///
/// 조각이 겹치면(화자 구분) 겹친 구간의 낱말은 앞 조각을 자른 곳(조용한 곳)을 기준으로 한 번만 가져온다: 낱말
/// 가운데가 그 앞이면 앞 조각에서, 뒤면 새 조각에서. 새 조각의 화자는 겹친 구간에서 앞 낱말들과 함께 말한 시간을
/// 표로 모아, 표가 많은 짝부터 앞의 화자에 하나씩 맞춘다(앞의 한 화자에는 새 조각의 한 화자만). 짝이 없는 화자는
/// 새 화자다.
#[derive(Debug, Default)]
pub struct Joined {
    pub words: Vec<Word>,
    /// 지금까지 나온 화자 수(다음 새 화자의 번호).
    speakers: u32,
}

impl Joined {
    /// 조각 하나의 낱말(`speaker`는 그 조각 안의 번호)을 잇는다. `from`은 조각이 시작하는 원본 시각, `cut`은 앞
    /// 조각이 끝난 시각이다(겹치지 않으면 `from`과 같다).
    pub fn add(&mut self, words: Vec<Word>, from: Tick, cut: Tick) {
        let mid = |w: &Word| Tick(w.start.0 + (w.end.0 - w.start.0) / 2);
        let (shared, fresh): (Vec<Word>, Vec<Word>) = if cut > from {
            self.words.retain(|w| mid(w) < cut);
            words.into_iter().partition(|w| mid(w) < cut)
        } else {
            (Vec::new(), words)
        };
        // (새 조각의 화자, 앞의 화자) → 겹친 구간에서 함께 말한 시간(틱).
        let before: Vec<(Tick, Tick, u32)> = self
            .words
            .iter()
            .filter(|w| w.end > from)
            .filter_map(|w| Some((w.start, w.end, w.speaker?)))
            .collect();
        let mut votes: BTreeMap<(u32, u32), i64> = BTreeMap::new();
        for w in &shared {
            let Some(mine) = w.speaker else { continue };
            for &(start, end, theirs) in &before {
                let together = w.end.min(end).0 - w.start.max(start).0;
                if together > 0 {
                    *votes.entry((mine, theirs)).or_default() += together;
                }
            }
        }
        let mut pairs: Vec<((u32, u32), i64)> = votes.into_iter().collect();
        pairs.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let mut map: BTreeMap<u32, u32> = BTreeMap::new();
        for ((mine, theirs), _) in pairs {
            if !map.contains_key(&mine) && !map.values().any(|t| *t == theirs) {
                map.insert(mine, theirs);
            }
        }
        for mut w in fresh {
            if let Some(mine) = w.speaker {
                let next = &mut self.speakers;
                w.speaker = Some(*map.entry(mine).or_insert_with(|| {
                    *next += 1;
                    *next - 1
                }));
            }
            self.words.push(w);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(x: f64) -> Tick {
        ticks(x)
    }

    #[test]
    fn openai_words_are_moved_by_the_chunk_offset() {
        let body = r#"{"task":"transcribe","language":"korean","duration":3.1,"text":"안녕하세요 여러분",
            "words":[{"word":"안녕하세요","start":0.0,"end":0.82},{"word":"여러분","start":0.9,"end":1.5}],
            "segments":[{"id":0,"seek":0,"start":0.0,"end":1.5,"text":"안녕하세요 여러분"}]}"#;
        let heard = parse(body.as_bytes(), 600.0, false).unwrap();
        assert!(!heard.spread);
        assert_eq!(heard.language.as_deref(), Some("korean"));
        assert_eq!(
            heard.words,
            [
                Word::new("안녕하세요", s(600.0), s(600.82)),
                Word::new("여러분", s(600.9), s(601.5)),
            ]
        );
    }

    #[test]
    fn segments_without_words_are_spread_over_their_time() {
        let body = br#"{"text":"ab c","segments":[{"start":1.0,"end":2.0,"text":" ab c"}],"words":null}"#;
        let heard = parse(body, 10.0, false).unwrap();
        assert!(heard.spread);
        // "ab"는 3칸, "c"는 2칸: 11.0–11.6, 11.6–12.0.
        assert_eq!(
            heard.words,
            [Word::new("ab", s(11.0), s(11.6)), Word::new("c", s(11.6), s(12.0))]
        );
    }

    #[test]
    fn openrouter_audio_events_are_not_words_and_silence_is_empty() {
        let body = r#"{"text":"네","words":[{"word":"(웃음)","start":0.1,"end":0.5,"type":"audio_event"},
            {"word":"네","start":0.6,"end":0.8,"type":"word","confidence":0.9}]}"#;
        assert_eq!(
            parse(body.as_bytes(), 0.0, false).unwrap().words,
            [Word::new("네", s(0.6), s(0.8))]
        );
        let quiet = parse(br#"{"text":""}"#, 0.0, false).unwrap();
        assert!(quiet.words.is_empty() && !quiet.spread);
        assert!(parse(b"<html>", 0.0, false).is_err());
    }

    #[test]
    fn requests_name_the_model_language_and_the_file_only() {
        let chunk = Path::new("/tmp/katarina-speech-1/chunk-001.flac");
        let r = request(
            Provider::OpenRouter,
            "sk-test-0000",
            "openai/whisper-large-v3",
            "ko",
            chunk,
            false,
        );
        assert_eq!(r.url, "https://openrouter.ai/api/v1/audio/transcriptions");
        assert_eq!(r.header("Authorization"), Some("Bearer sk-test-0000"));
        assert_eq!(
            fields(&r),
            [
                ("model", "openai/whisper-large-v3"),
                ("response_format", "verbose_json"),
                ("timestamp_granularities[]", "word"),
                ("timestamp_granularities[]", "segment"),
                ("language", "ko"),
            ]
        );
        let r = request(Provider::OpenAi, "sk-test-0000", "whisper-1", "", chunk, false);
        assert_eq!(r.url, "https://api.openai.com/v1/audio/transcriptions");
        assert!(!fields(&r).iter().any(|(name, _)| *name == "language"));
    }

    /// multipart의 글 칸들.
    fn fields(r: &Request) -> Vec<(&str, &str)> {
        let Body::Form(parts) = &r.body else {
            panic!("multipart")
        };
        parts
            .iter()
            .filter_map(|p| match p {
                Part::Text { name, value } => Some((name.as_str(), value.as_str())),
                Part::File { .. } => None,
            })
            .collect()
    }

    #[test]
    fn diarizing_asks_openrouter_for_speakers_and_openai_for_its_diarized_format() {
        let chunk = Path::new("/tmp/katarina-speech-1/chunk-001.flac");
        let r = request(Provider::OpenRouter, "k", "elevenlabs/scribe-v2", "ko", chunk, true);
        assert_eq!(
            fields(&r),
            [
                ("model", "elevenlabs/scribe-v2"),
                ("response_format", "verbose_json"),
                ("timestamp_granularities[]", "word"),
                ("timestamp_granularities[]", "segment"),
                ("diarize", "true"),
                ("language", "ko"),
            ]
        );
        // OpenAI의 화자 구분 모델은 낱말 시각을 주지 않고 timestamp_granularities를 받지 않는다.
        let r = request(Provider::OpenAi, "k", "gpt-4o-transcribe-diarize", "ko", chunk, true);
        assert_eq!(
            fields(&r),
            [
                ("model", "gpt-4o-transcribe-diarize"),
                ("response_format", "diarized_json"),
                ("chunking_strategy", "auto"),
                ("language", "ko"),
            ]
        );
    }

    #[test]
    fn speakers_are_numbered_in_the_order_they_first_speak_within_a_chunk() {
        // OpenRouter: 낱말마다 번호, 이름표만 있는 낱말, 덩어리에만 화자가 있는 낱말.
        let body = r#"{"text":"네 맞아요 그렇죠 좋아요","words":[
            {"word":"네","start":0.0,"end":0.4,"speaker":3,"speaker_label":"speaker_3"},
            {"word":"맞아요","start":0.5,"end":1.0,"speaker":1},
            {"word":"그렇죠","start":1.1,"end":1.6,"speaker_label":"speaker_3"},
            {"word":"좋아요","start":2.1,"end":2.6}],
            "segments":[{"id":0,"start":2.0,"end":3.0,"text":"좋아요","speaker":1}]}"#;
        let heard = parse(body.as_bytes(), 0.0, true).unwrap();
        let speakers: Vec<Option<u32>> = heard.words.iter().map(|w| w.speaker).collect();
        // "#3"과 "speaker_3"은 다른 이름표다.
        assert_eq!(speakers, [Some(0), Some(1), Some(2), Some(1)]);
        // 화자 구분을 하지 않으면 화자는 없다.
        let plain = parse(body.as_bytes(), 0.0, false).unwrap();
        assert!(plain.words.iter().all(|w| w.speaker.is_none()));

        // OpenAI diarized_json: 덩어리만, 화자는 "A"·"B".
        let body = r#"{"task":"transcribe","duration":4.0,"text":"하나 둘 셋","segments":[
            {"type":"transcript.text.segment","id":"seg_0","start":0.0,"end":1.0,"text":"하나 둘","speaker":"B"},
            {"type":"transcript.text.segment","id":"seg_1","start":1.5,"end":2.0,"text":"셋","speaker":"A"}]}"#;
        let heard = parse(body.as_bytes(), 0.0, true).unwrap();
        assert!(heard.spread);
        let got: Vec<(&str, Option<u32>)> = heard.words.iter().map(|w| (w.text.as_str(), w.speaker)).collect();
        assert_eq!(got, [("하나", Some(0)), ("둘", Some(0)), ("셋", Some(1))]);
    }

    fn word(text: &str, start: f64, end: f64, speaker: u32) -> Word {
        let mut w = Word::new(text, s(start), s(end));
        w.speaker = Some(speaker);
        w
    }

    fn texts_and_speakers(words: &[Word]) -> Vec<(&str, Option<u32>)> {
        words.iter().map(|w| (w.text.as_str(), w.speaker)).collect()
    }

    #[test]
    fn overlapping_chunks_keep_each_word_once_and_carry_their_speakers_over() {
        let mut joined = Joined::default();
        // 첫 조각 0–10초: 0번(가)과 1번(나)이 번갈아 말한다.
        joined.add(
            vec![
                word("가1", 1.0, 2.0, 0),
                word("나1", 3.0, 4.0, 1),
                word("가2", 6.0, 7.0, 0),
                word("나2", 8.0, 9.5, 1),
            ],
            s(0.0),
            s(0.0),
        );
        // 둘째 조각 5–20초(5–10초가 겹친다): 서비스는 나를 0번, 가를 1번, 새 사람(다)을 2번이라 부른다. 겹친
        // 구간의 낱말은 시각이 조금 다르게 다시 들린다.
        joined.add(
            vec![
                word("가2", 6.1, 7.0, 1),
                word("나2", 8.0, 9.4, 0),
                word("나3", 10.5, 11.0, 0),
                word("다1", 12.0, 13.0, 2),
                word("가3", 14.0, 15.0, 1),
            ],
            s(5.0),
            s(10.0),
        );
        assert_eq!(
            texts_and_speakers(&joined.words),
            [
                ("가1", Some(0)),
                ("나1", Some(1)),
                ("가2", Some(0)),
                ("나2", Some(1)),
                ("나3", Some(1)),
                ("다1", Some(2)),
                ("가3", Some(0)),
            ]
        );
        // 셋째 조각 18–30초: 겹친 구간(18–20초)에 아무도 말하지 않으면 맞출 수 없어 모두 새 화자다.
        joined.add(vec![word("가4", 21.0, 22.0, 0)], s(18.0), s(20.0));
        assert_eq!(joined.words.last().unwrap().speaker, Some(3));
    }

    #[test]
    fn two_speakers_in_a_chunk_never_merge_into_one() {
        let mut joined = Joined::default();
        joined.add(vec![word("가", 1.0, 4.0, 0)], s(0.0), s(0.0));
        // 겹친 구간에서 둘 다 가와 함께 말했지만 더 오래 함께 말한 1번만 가다. 0번은 새 화자다.
        joined.add(
            vec![
                word("x", 1.0, 1.5, 0),
                word("y", 1.5, 3.9, 1),
                word("z", 6.0, 7.0, 0),
                word("w", 7.0, 8.0, 1),
            ],
            s(0.5),
            s(4.5),
        );
        assert_eq!(
            texts_and_speakers(&joined.words),
            [("가", Some(0)), ("z", Some(1)), ("w", Some(0))]
        );
    }

    #[test]
    fn without_an_overlap_chunks_are_appended_as_they_are() {
        let mut joined = Joined::default();
        // 첫 조각 0–10초. 서비스가 조각 끝을 조금 넘겨 놓은 낱말도 그대로 둔다(겹치지 않으면 버리지 않는다).
        joined.add(
            vec![Word::new("a", s(0.0), s(1.0)), Word::new("b", s(9.8), s(10.6))],
            s(0.0),
            s(0.0),
        );
        joined.add(vec![Word::new("c", s(10.6), s(11.0))], s(10.0), s(10.0));
        assert_eq!(
            texts_and_speakers(&joined.words),
            [("a", None), ("b", None), ("c", None)]
        );
    }
}
