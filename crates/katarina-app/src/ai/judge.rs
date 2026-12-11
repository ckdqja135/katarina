//! 추임새 판단: 뜻이 있는 말로도 쓰이는 낱말(그, 저, 이제…)이 이 자리에서 추임새로만 쓰였는지 AI에게 묻는다.
//!
//! 보내는 것은 낱말(번호와 글)과 후보 번호뿐이고, 답은 후보 번호 가운데 추임새인 것만 받는다(그 밖의 번호는
//! 버린다). 긴 대본은 [`CHUNK_WORDS`]개씩 앞뒤 낱말을 조금 붙여 나눠 묻는다.
//!
//! - Claude: `POST https://api.anthropic.com/v1/messages`(`x-api-key`, `anthropic-version`, 구조화된 출력
//!   `output_config.format`). `stop_reason`이 `refusal`이나 `max_tokens`면 답을 쓰지 않는다.
//! - OpenAI·OpenRouter: `POST …/chat/completions`(`response_format`의 `json_schema`). `refusal`이 있거나
//!   `finish_reason`이 `length`·`content_filter`면 답을 쓰지 않는다.

use std::time::Duration;

use katarina_i18n::t;
use serde_json::{Value, json};

use super::{Body, Provider, Request};

/// 한 번에 묻는 낱말 수.
pub const CHUNK_WORDS: usize = 400;
/// 나눈 곳 앞뒤에 붙이는 낱말 수(문맥).
const CONTEXT: usize = 20;
/// 응답을 기다리는 가장 긴 시간.
const TIMEOUT: Duration = Duration::from_secs(300);
/// Claude API 판.
const ANTHROPIC_VERSION: &str = "2026-10-21";

const INSTRUCTIONS: &str = "You help edit the transcript of a spoken video. Some candidate words may be \
fillers: hesitation words that carry no meaning in their place, such as the Korean words 그, 저, 이제, 막, 약간, \
뭐, 좀, 그냥 or 진짜 when they only fill a pause. For each candidate index, decide whether that word, in its \
context, is used only as a filler and can be cut without changing the meaning. Return only candidate indices \
you are confident about. Leave out every word that carries meaning (for example 그 사람, 저기요, 좀 더, \
진짜 맛있다).";

/// 한 번에 묻는 낱말들.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Batch {
    /// (대본의 낱말 번호, 글).
    pub words: Vec<(usize, String)>,
    /// 이 묶음의 후보 번호.
    pub candidates: Vec<usize>,
}

/// 후보가 있는 곳만 [`CHUNK_WORDS`]개씩 나눈다(앞뒤 [`CONTEXT`]개는 문맥으로만 붙인다).
pub fn batches(words: &[String], candidates: &[usize]) -> Vec<Batch> {
    let mut out = Vec::new();
    for start in (0..words.len()).step_by(CHUNK_WORDS) {
        let end = (start + CHUNK_WORDS).min(words.len());
        let mine: Vec<usize> = candidates
            .iter()
            .copied()
            .filter(|i| (start..end).contains(i))
            .collect();
        if mine.is_empty() {
            continue;
        }
        let from = start.saturating_sub(CONTEXT);
        let to = (end + CONTEXT).min(words.len());
        out.push(Batch {
            words: (from..to).map(|i| (i, words[i].clone())).collect(),
            candidates: mine,
        });
    }
    out
}

/// 답의 모양: `{"fillers": [번호…]}`.
fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "fillers": {"type": "array", "items": {"type": "integer"}}
        },
        "required": ["fillers"],
        "additionalProperties": false
    })
}

fn prompt(batch: &Batch) -> String {
    let mut text = String::from("Transcript words (index, tab, word):\n");
    for (i, w) in &batch.words {
        text.push_str(&format!("{i}\t{w}\n"));
    }
    let candidates: Vec<String> = batch.candidates.iter().map(usize::to_string).collect();
    text.push_str(&format!(
        "\nCandidate indices: {}\nAnswer with the candidate indices that are fillers.",
        candidates.join(", ")
    ));
    text
}

/// `batch`를 묻는 요청.
pub fn request(provider: Provider, key: &str, model: &str, batch: &Batch) -> Request {
    let (url, headers, body) = match provider {
        Provider::Claude => (
            "https://api.anthropic.com/v1/messages",
            vec![
                ("x-api-key".to_string(), key.to_string()),
                ("anthropic-version".to_string(), ANTHROPIC_VERSION.to_string()),
                (
                    "anthropic-beta".to_string(),
                    "server-side-fallback-2026-07-01".to_string(),
                ),
            ],
            json!({
                "model": model,
                "max_tokens": 16000,
                "fallbacks": "default",
                "system": INSTRUCTIONS,
                "messages": [{"role": "user", "content": prompt(batch)}],
                "output_config": {
                    "effort": "low",
                    "format": {"type": "json_schema", "schema": schema()}
                }
            }),
        ),
        Provider::OpenAi | Provider::OpenRouter => (
            if provider == Provider::OpenAi {
                "https://api.openai.com/v1/chat/completions"
            } else {
                "https://openrouter.ai/api/v1/chat/completions"
            },
            vec![("Authorization".to_string(), format!("Bearer {key}"))],
            json!({
                "model": model,
                "max_completion_tokens": 16000,
                "messages": [
                    {"role": "system", "content": INSTRUCTIONS},
                    {"role": "user", "content": prompt(batch)}
                ],
                "response_format": {
                    "type": "json_schema",
                    "json_schema": {"name": "fillers", "strict": true, "schema": schema()}
                }
            }),
        ),
    };
    Request {
        url: url.into(),
        headers,
        body: Body::Json(body.to_string()),
        timeout: TIMEOUT,
    }
}

/// 묶음 하나의 답.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// 추임새로 판단한 후보 번호(후보가 아닌 번호는 뺐다).
    Fillers(Vec<usize>),
    /// 답을 쓸 수 없다(거절, 잘림, 읽을 수 없는 답). 화면에 보일 까닭.
    Unusable(&'static str),
}

/// 응답을 읽는다.
pub fn parse(provider: Provider, body: &[u8], batch: &Batch) -> Verdict {
    let Ok(value) = serde_json::from_slice::<Value>(body) else {
        return Verdict::Unusable(t!("답을 읽지 못했습니다"));
    };
    let text = match provider {
        Provider::Claude => {
            // 거절이나 잘린 답은 쓰지 않는다(stop_reason을 먼저 본다).
            match value.get("stop_reason").and_then(Value::as_str) {
                Some("refusal") => return Verdict::Unusable(t!("AI가 판단을 거절했습니다")),
                Some("max_tokens") => return Verdict::Unusable(t!("AI의 답이 잘렸습니다")),
                _ => {}
            }
            let blocks = value.get("content").and_then(Value::as_array);
            blocks
                .into_iter()
                .flatten()
                .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .collect::<String>()
        }
        Provider::OpenAi | Provider::OpenRouter => {
            let choice = value.get("choices").and_then(|c| c.get(0));
            let Some(choice) = choice else {
                return Verdict::Unusable(t!("답을 읽지 못했습니다"));
            };
            match choice.get("finish_reason").and_then(Value::as_str) {
                Some("length") => return Verdict::Unusable(t!("AI의 답이 잘렸습니다")),
                Some("content_filter") => return Verdict::Unusable(t!("AI가 판단을 거절했습니다")),
                _ => {}
            }
            let message = choice.get("message");
            if message
                .and_then(|m| m.get("refusal"))
                .is_some_and(|r| r.as_str().is_some_and(|r| !r.is_empty()))
            {
                return Verdict::Unusable(t!("AI가 판단을 거절했습니다"));
            }
            message
                .and_then(|m| m.get("content"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        }
    };
    let Some(list) = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v.get("fillers").and_then(Value::as_array).cloned())
    else {
        return Verdict::Unusable(t!("답을 읽지 못했습니다"));
    };
    let mut fillers: Vec<usize> = list
        .iter()
        .filter_map(Value::as_u64)
        .map(|i| i as usize)
        .filter(|i| batch.candidates.contains(i))
        .collect();
    fillers.sort_unstable();
    fillers.dedup();
    Verdict::Fillers(fillers)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batch() -> Batch {
        Batch {
            words: vec![
                (0, "그".into()),
                (1, "사람이".into()),
                (2, "그".into()),
                (3, "왔어요".into()),
            ],
            candidates: vec![0, 2],
        }
    }

    #[test]
    fn long_transcripts_are_asked_in_pieces_with_some_context() {
        let words: Vec<String> = (0..1000).map(|i| format!("w{i}")).collect();
        let b = batches(&words, &[5, 450, 455]);
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].candidates, [5]);
        assert_eq!(b[0].words.first().unwrap().0, 0);
        assert_eq!(b[0].words.last().unwrap().0, CHUNK_WORDS + CONTEXT - 1);
        assert_eq!(b[1].candidates, [450, 455]);
        assert_eq!(b[1].words.first().unwrap().0, CHUNK_WORDS - CONTEXT);
        assert!(batches(&words, &[]).is_empty());
    }

    #[test]
    fn the_claude_request_asks_for_structured_output_only() {
        let r = request(Provider::Claude, "sk-ant-test-0000", "claude-opus-5-5", &batch());
        assert_eq!(r.url, "https://api.anthropic.com/v1/messages");
        assert_eq!(r.header("x-api-key"), Some("sk-ant-test-0000"));
        assert_eq!(r.header("anthropic-version"), Some(ANTHROPIC_VERSION));
        let Body::Json(json) = &r.body else { panic!("json") };
        let v: Value = serde_json::from_str(json).unwrap();
        assert_eq!(v["model"], "claude-opus-5-5");
        assert_eq!(v["max_tokens"], 16000);
        assert_eq!(v["output_config"]["effort"], "low");
        assert_eq!(v["output_config"]["format"]["schema"]["additionalProperties"], false);
        for absent in ["thinking", "temperature", "top_p", "top_k"] {
            assert!(v.get(absent).is_none(), "{absent}");
        }
        // 미리 채운 답은 없다: 마지막 메시지는 사용자의 것이다.
        assert_eq!(v["messages"].as_array().unwrap().last().unwrap()["role"], "user");
        assert!(!json.contains("sk-ant"), "the key stays in the header");
    }

    #[test]
    fn answers_are_checked_against_the_candidates() {
        let claude = |stop: &str, text: &str| {
            json!({"stop_reason": stop, "content": [
                {"type": "thinking", "thinking": ""},
                {"type": "text", "text": text}
            ]})
            .to_string()
        };
        let b = batch();
        let v = parse(
            Provider::Claude,
            claude("end_turn", r#"{"fillers":[2,3,2,99]}"#).as_bytes(),
            &b,
        );
        assert_eq!(v, Verdict::Fillers(vec![2]));
        assert!(matches!(
            parse(Provider::Claude, claude("refusal", "").as_bytes(), &b),
            Verdict::Unusable(_)
        ));
        assert!(matches!(
            parse(Provider::Claude, claude("max_tokens", r#"{"fill"#).as_bytes(), &b),
            Verdict::Unusable(_)
        ));
        let chat = |finish: &str, content: &str, refusal: Value| {
            json!({"choices": [{"finish_reason": finish, "message": {"role": "assistant", "content": content, "refusal": refusal}}]})
                .to_string()
        };
        let v = parse(
            Provider::OpenAi,
            chat("stop", r#"{"fillers":[0]}"#, Value::Null).as_bytes(),
            &b,
        );
        assert_eq!(v, Verdict::Fillers(vec![0]));
        assert!(matches!(
            parse(Provider::OpenRouter, chat("stop", "", json!("no")).as_bytes(), &b),
            Verdict::Unusable(_)
        ));
        assert!(matches!(
            parse(Provider::OpenAi, chat("length", "{", Value::Null).as_bytes(), &b),
            Verdict::Unusable(_)
        ));
        assert!(matches!(parse(Provider::OpenAi, b"oops", &b), Verdict::Unusable(_)));
    }
}
