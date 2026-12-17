//! 단위 테스트의 가짜 전송: 정해 둔 응답을 차례로 주고 받은 요청을 남긴다. 네트워크는 쓰지 않는다.

use std::collections::VecDeque;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use crate::ai::{Exchange, Http, HttpError, Method, Payload, Reply, Request, Response};

/// 받은 요청.
#[derive(Clone, Debug)]
pub struct Seen {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub payload: Payload,
    /// 파일을 보낸 요청이면 그때 파일이 있었는지.
    pub file_there: bool,
}

impl Seen {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// 글 본문.
    pub fn text(&self) -> String {
        match &self.payload {
            Payload::Text(text) => text.clone(),
            _ => String::new(),
        }
    }
}

/// 응답 하나: 파일을 보내는 요청이면 그 가운데 몇 바이트를 보냈다고 알릴지와 답.
pub struct Answer {
    pub sent: Option<u64>,
    pub reply: Result<Reply, HttpError>,
}

#[derive(Default)]
pub struct Fake {
    answers: Mutex<VecDeque<Answer>>,
    seen: Mutex<Vec<Seen>>,
}

impl Fake {
    pub fn answering(answers: Vec<Answer>) -> Arc<Fake> {
        Arc::new(Fake {
            answers: Mutex::new(answers.into()),
            ..Fake::default()
        })
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
}

impl Http for Fake {
    fn send(&self, _: &Request, _: &AtomicBool) -> Result<Response, HttpError> {
        Err(HttpError::Failed("unexpected plain request".into()))
    }

    fn exchange(&self, request: &Exchange, progress: &dyn Fn(u64), _: &AtomicBool) -> Result<Reply, HttpError> {
        let file_there = matches!(&request.payload, Payload::File { path, .. } if path.is_file());
        self.seen.lock().unwrap().push(Seen {
            method: request.method,
            url: request.url.clone(),
            headers: request.headers.clone(),
            payload: request.payload.clone(),
            file_there,
        });
        let answer = self.answers.lock().unwrap().pop_front().unwrap_or(Answer {
            sent: None,
            reply: Err(HttpError::Failed("no answer left".into())),
        });
        if let Some(sent) = answer.sent {
            progress(sent);
        }
        answer.reply
    }
}

/// 본문만 있는 응답.
pub fn json(status: u16, body: &str) -> Answer {
    reply(status, &[], body)
}

/// 머리글과 본문이 있는 응답.
pub fn reply(status: u16, headers: &[(&str, &str)], body: &str) -> Answer {
    Answer {
        sent: None,
        reply: Ok(Reply {
            status,
            headers: headers.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect(),
            body: body.as_bytes().to_vec(),
        }),
    }
}

/// 응답을 받지 못했다.
pub fn fail(error: HttpError) -> Answer {
    Answer {
        sent: None,
        reply: Err(error),
    }
}

/// `sent`바이트를 보낸 뒤의 답.
pub fn after(sent: u64, answer: Answer) -> Answer {
    Answer {
        sent: Some(sent),
        ..answer
    }
}
