//! 쇼츠 ▸ 쇼츠 후보 찾기…: 창에서 후보를 찾고, 소스 모니터에서 보고, 세로 쇼츠를 만든다. 대본이 있으면 자막도
//! 넣는다. AI로 다시 고르기는 가짜 키와 가짜 전송으로 본다(실제 키체인과 네트워크는 쓰지 않는다).

mod common;

use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::accesskit::Toggled;
use eframe::egui::{Key, Modifiers, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::ai::{Body, Http, HttpError, KeyStore, MemoryKeys, Provider, Request, Response};
use katarina_app::{KatarinaApp, Services};
use katarina_core::{FxKind, SHORTS_SIZE};
use katarina_testkit as kit;

/// 0~40초: 회색에 작은 소리. 40~70초: 3초마다 바뀌는 움직이는 그림에 큰 소리. 70~90초: 다시 회색에 작은 소리.
fn make_movie(path: &Path) {
    let tools = kit::tools();
    let busy: String = (0..10)
        .map(|i| {
            let source = [
                "testsrc2=s=320x180:r=30",
                "mandelbrot=s=320x180:r=30",
                "life=s=320x180:r=30:mold=10:seed=1",
            ][i % 3];
            format!("{source},trim=duration=3,setpts=PTS-STARTPTS,format=yuv420p[b{i}];")
        })
        .collect();
    let joined: String = (0..10).map(|i| format!("[b{i}]")).collect();
    let graph = format!(
        "color=c=gray:s=320x180:r=30:d=40,format=yuv420p[a];{busy}\
         color=c=gray:s=320x180:r=30:d=20,format=yuv420p[c];\
         [a]{joined}[c]concat=n=12:v=1:a=0[v];\
         sine=f=220:d=40,volume=0.02[qa];sine=f=880:d=30[la];sine=f=220:d=20,volume=0.02[qc];\
         [qa][la][qc]concat=n=3:v=0:a=1[s]"
    );
    kit::run(
        Command::new(&tools.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-filter_complex", &graph])
            .args(["-map", "[v]", "-map", "[s]", "-c:v", "libx264", "-preset", "ultrafast"])
            .args(["-c:a", "aac", "-y"])
            .arg(path),
    );
}

fn steps(harness: &mut Harness<'static, KatarinaApp>, n: usize) {
    for _ in 0..n {
        harness.step();
    }
}

fn wait(harness: &mut Harness<'static, KatarinaApp>, what: &str, done: impl Fn(&KatarinaApp) -> bool) {
    let started = Instant::now();
    while !done(harness.state()) {
        harness.step();
        assert!(started.elapsed() < Duration::from_secs(90), "{what} did not happen");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn menu(harness: &mut Harness<'static, KatarinaApp>, path: &[&str]) {
    for name in path {
        harness
            .get_all_by_role(Role::Button)
            .find(|node| node.accesskit_node().label().is_some_and(|label| label == *name))
            .unwrap_or_else(|| panic!("no menu item {name:?}"))
            .click();
        // 새로 뜬 창은 첫 장에 크기만 잰다.
        steps(harness, 3);
    }
}

fn press_first(harness: &mut Harness<'static, KatarinaApp>, label: &str) {
    harness
        .get_all_by_role_and_label(Role::Button, label)
        .next()
        .unwrap_or_else(|| panic!("no button {label:?}"))
        .click();
    steps(harness, 3);
}

#[test]
fn shorts_are_found_shown_in_the_source_and_made_vertical() {
    let dir = tempfile::tempdir().unwrap();
    let movie = dir.path().join("강연.mp4");
    make_movie(&movie);
    let mut queue = Some(movie);
    let mut harness = common::harness(Services {
        pick_import: Box::new(move || queue.take()),
        ..common::services()
    });
    harness.set_size(eframe::egui::vec2(1280.0, 900.0));
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
    wait(&mut harness, "importing", |app| app.project().assets().len() == 1);
    steps(&mut harness, 2);
    let asset = harness.state().project().assets()[0].id;

    // 메뉴로 창을 열면 하나뿐인 영상의 후보를 바로 찾기 시작한다.
    menu(&mut harness, &["쇼츠", "쇼츠 후보 찾기…"]);
    assert!(harness.state().shorts_busy());
    harness.get_by_label("쇼츠 후보");
    wait(&mut harness, "finding shorts", |app| !app.shorts_busy());
    steps(&mut harness, 2);
    let first = harness.state().shorts_candidates().expect("found")[0].clone();
    assert!(first.start >= 38.0 && first.end <= 72.0, "{first:?}");
    harness.get_by_label("다시 찾기");
    common::check_names(&harness);

    // 소스에서 보기: 소스 모니터에 그 구간이 시작·끝 표시로 열린다.
    press_first(&mut harness, "소스에서 보기");
    let marks = harness.state().project().source_marks(asset);
    let seconds = |t: katarina_core::Tick| t.0 as f64 / katarina_core::TICKS_PER_SECOND as f64;
    assert!(
        (seconds(marks.mark_in.unwrap()) - first.start).abs() < 0.05,
        "{marks:?}"
    );
    assert!((seconds(marks.mark_out.unwrap()) - first.end).abs() < 0.1, "{marks:?}");

    // 세로 쇼츠 만들기: 1080×1920 새 시퀀스에 그 구간이 놓이고 자동 리프레임이 걸린다.
    let sequences = harness.state().project().sequences().count();
    press_first(&mut harness, "세로 쇼츠 만들기");
    let project = harness.state().project();
    assert_eq!(project.history().last().unwrap().label, "세로 쇼츠 만들기");
    assert_eq!(project.sequences().count(), sequences + 1);
    let seq = project.sequence().unwrap();
    assert_eq!(seq.name, "강연.mp4 쇼츠 1");
    assert_eq!((seq.output().width, seq.output().height), SHORTS_SIZE);
    let clip = &seq.video_tracks()[0].clips()[0];
    assert_eq!(clip.fx[0].kind, FxKind::AutoReframe);
    let length = (clip.end().0 - clip.start.0) as f64 / 30.0;
    assert!((length - first.len()).abs() < 0.1, "{length} vs {first:?}");

    // 다시 찾다가 취소하면 찾던 일만 멈추고 전에 찾은 후보는 남는다.
    press_first(&mut harness, "다시 찾기");
    assert!(harness.state().shorts_busy());
    press_first(&mut harness, "취소");
    assert!(!harness.state().shorts_busy());
    assert_eq!(harness.state().shorts_candidates().unwrap()[0], first);
}

/// 가짜 키. 실제 키는 쓰지 않는다.
const KEY: &str = "sk-test-0000";

/// 0~20초: 4초마다 바뀌는 그림에 소리. 20~40초: 회색에 작은 소리. 40~60초: 2초마다 바뀌는 그림에 더 큰 소리.
/// 60~65초: 회색. 신호로는 뒤의 바쁜 곳이 첫 후보, 앞의 바쁜 곳이 둘째 후보다.
fn make_two_part_movie(path: &Path) {
    let tools = kit::tools();
    let sources = [
        "testsrc2=s=320x180:r=30",
        "mandelbrot=s=320x180:r=30",
        "life=s=320x180:r=30:mold=10:seed=1",
    ];
    let part = |name: &str, n: usize, each: u32| -> (String, String) {
        let graph = (0..n)
            .map(|i| {
                format!(
                    "{},trim=duration={each},setpts=PTS-STARTPTS,format=yuv420p[{name}{i}];",
                    sources[i % 3]
                )
            })
            .collect();
        (graph, (0..n).map(|i| format!("[{name}{i}]")).collect())
    };
    let ((a, a_out), (b, b_out)) = (part("a", 5, 4), part("b", 10, 2));
    let graph = format!(
        "{a}{b}color=c=gray:s=320x180:r=30:d=20,format=yuv420p[g];color=c=gray:s=320x180:r=30:d=5,format=yuv420p[h];\
         {a_out}[g]{b_out}[h]concat=n=17:v=1:a=0[v];\
         sine=f=880:d=20,volume=0.3[la];sine=f=220:d=20,volume=0.02[qa];sine=f=660:d=20[lb];\
         sine=f=220:d=5,volume=0.02[qb];[la][qa][lb][qb]concat=n=4:v=0:a=1[s]"
    );
    kit::run(
        Command::new(&tools.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-filter_complex", &graph])
            .args(["-map", "[v]", "-map", "[s]", "-c:v", "libx264", "-preset", "ultrafast"])
            .args(["-c:a", "aac", "-y"])
            .arg(path),
    );
}

/// 받아쓰기(OpenAI verbose_json): 앞의 바쁜 곳(5~8초)과 뒤의 바쁜 곳(45~48초)에 말이 있다.
const HEARD: &str = r#"{"task":"transcribe","language":"korean","duration":65.0,
  "text":"고양이가 피아노를 칩니다 그냥 회색 화면이에요",
  "words":[
    {"word":"고양이가","start":5.0,"end":5.5},
    {"word":"피아노를","start":6.0,"end":6.5},
    {"word":"칩니다","start":7.0,"end":7.5},
    {"word":"그냥","start":45.0,"end":45.4},
    {"word":"회색","start":46.0,"end":46.4},
    {"word":"화면이에요","start":47.0,"end":47.6}
  ]}"#;

const CAT_REASON: &str = "고양이가 피아노를 쳐서 눈길을 끕니다.";
const CAT_TITLE: &str = "피아노 치는 고양이";

/// 받아쓰기에는 [`HEARD`]를, Claude에는 보낸 대사에 따라 답을 주는 전송. 실제 네트워크는 쓰지 않는다.
#[derive(Default)]
struct Fake {
    /// 받은 요청: (주소, JSON 본문).
    seen: Mutex<Vec<(String, Option<String>)>>,
    /// 켜면 Claude 요청은 취소될 때까지 기다린다.
    hold: AtomicBool,
}

impl Fake {
    fn claude_requests(&self) -> Vec<serde_json::Value> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(url, _)| url == "https://api.anthropic.com/v1/messages")
            .map(|(_, json)| serde_json::from_str(json.as_deref().unwrap()).unwrap())
            .collect()
    }
}

impl Http for Fake {
    fn send(&self, request: &Request, cancel: &AtomicBool) -> Result<Response, HttpError> {
        let json = match &request.body {
            Body::Json(json) => Some(json.clone()),
            Body::Form(_) => None,
        };
        self.seen.lock().unwrap().push((request.url.clone(), json.clone()));
        let ok = |body: String| {
            Ok(Response {
                status: 200,
                body: body.into_bytes(),
            })
        };
        let Some(json) = json else {
            return ok(HEARD.to_string());
        };
        if self.hold.load(Ordering::Acquire) {
            while !cancel.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
            }
            return Err(HttpError::Cancelled);
        }
        let answer = if json.contains("고양이가") {
            serde_json::json!({"score": 95, "reason": CAT_REASON, "title": CAT_TITLE})
        } else {
            serde_json::json!({"score": 10, "reason": "회색 화면이 길어 지루합니다.", "title": "회색 화면"})
        };
        let body = serde_json::json!({
            "id": "msg_test", "type": "message", "role": "assistant", "stop_reason": "end_turn",
            "content": [{"type": "text", "text": answer.to_string()}]
        });
        ok(body.to_string())
    }
}

fn disabled(harness: &Harness<'static, KatarinaApp>, label: &str) -> bool {
    harness
        .get_by_role_and_label(Role::Button, label)
        .accesskit_node()
        .is_disabled()
}

#[test]
fn the_ai_rescores_the_candidates_from_frames_and_the_transcript() {
    let dir = tempfile::tempdir().unwrap();
    let movie = dir.path().join("두 장면.mp4");
    make_two_part_movie(&movie);
    let keys = Arc::new(MemoryKeys::default());
    keys.set(Provider::OpenAi, KEY).unwrap();
    keys.set(Provider::Claude, KEY).unwrap();
    let fake = Arc::new(Fake::default());
    let mut queue = Some(movie);
    let mut harness = common::harness(Services {
        pick_import: Box::new(move || queue.take()),
        keys,
        http: fake.clone(),
        ..common::services()
    });
    harness.set_size(eframe::egui::vec2(1280.0, 900.0));
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
    wait(&mut harness, "importing", |app| app.project().assets().len() == 1);
    steps(&mut harness, 2);
    let asset = harness.state().project().assets()[0].id;
    menu(&mut harness, &["쇼츠", "쇼츠 후보 찾기…"]);
    wait(&mut harness, "finding shorts", |app| !app.shorts_busy());
    steps(&mut harness, 2);

    // 신호로는 뒤의 바쁜 곳이 먼저다.
    let ranked = harness.state().shorts_ranked().expect("found");
    assert_eq!(ranked.len(), 2, "{ranked:?}");
    let (busy, cat) = (ranked[0].candidate.clone(), ranked[1].candidate.clone());
    assert!(busy.start >= 38.0 && cat.end <= 20.0, "{ranked:?}");
    assert!(ranked.iter().all(|r| r.ai.is_none()));

    // 추임새 판단에 쓸 곳을 고르기 전에는 누를 수 없다. 대본이 없다는 것도 보인다.
    assert!(disabled(&harness, "AI로 다시 고르기"));
    harness.get_by_label("대본이 없어 그림만 보고 고릅니다.");
    menu(&mut harness, &["AI", "AI 설정…"]);
    harness
        .get_by_role_and_label(Role::ComboBox, "추임새 판단에 쓸 곳")
        .click();
    steps(&mut harness, 3);
    harness
        .get_all_by_label("Claude")
        .find(|n| n.accesskit_node().role() != Role::Label)
        .expect("a Claude choice")
        .click();
    steps(&mut harness, 3);
    press_first(&mut harness, "닫기");
    assert!(!disabled(&harness, "AI로 다시 고르기"));

    // 창에서 AI 메뉴의 받아쓰기를 건다.
    press_first(&mut harness, "받아쓰기");
    wait(&mut harness, "transcribing", |app| !app.is_transcribing());
    steps(&mut harness, 2);
    assert!(harness.state().project().transcript(asset).is_some());
    assert!(harness.query_by_label("대본이 없어 그림만 보고 고릅니다.").is_none());

    // 보내기 전에 쓸 곳, 요청 수, 그림 수를 묻는다. 보내다가 취소하면 아무것도 바뀌지 않는다.
    fake.hold.store(true, Ordering::Release);
    press_first(&mut harness, "AI로 다시 고르기");
    harness.get_by_label(
        "Claude(claude-opus-5-5)에 요청 2번, 그림 6장을 보냅니다. 요청마다 Claude이(가) 요금을 매깁니다.",
    );
    common::check_names(&harness);
    press_first(&mut harness, "보내기");
    assert!(harness.state().shorts_rescoring());
    let started = Instant::now();
    while fake.claude_requests().is_empty() {
        harness.step();
        assert!(started.elapsed() < Duration::from_secs(60), "no request was sent");
        std::thread::sleep(Duration::from_millis(10));
    }
    press_first(&mut harness, "취소");
    assert!(!harness.state().shorts_rescoring());
    assert!(harness.state().shorts_ranked().unwrap().iter().all(|r| r.ai.is_none()));

    // 다시 보내면 AI의 점수로 앞의 바쁜 곳이 먼저 오고, 까닭과 제목 제안이 보인다.
    fake.hold.store(false, Ordering::Release);
    press_first(&mut harness, "AI로 다시 고르기");
    press_first(&mut harness, "보내기");
    wait(&mut harness, "rescoring", |app| !app.shorts_rescoring());
    steps(&mut harness, 2);
    let ranked = harness.state().shorts_ranked().unwrap();
    assert_eq!(ranked[0].candidate, cat, "{ranked:?}");
    assert_eq!(ranked[1].candidate, busy, "{ranked:?}");
    let ai = ranked[0].ai.as_ref().expect("judged");
    assert_eq!((ai.score, ai.title.as_str(), ai.heard), (95, CAT_TITLE, true));
    assert!(ranked[0].score > ranked[1].score, "{ranked:?}");
    let reason = harness.get_by_label(&format!("AI 평가: {CAT_REASON}")).rect();
    harness.get_by_label(&format!("제목 제안: {CAT_TITLE}"));
    let other = harness.get_by_label("AI 평가: 회색 화면이 길어 지루합니다.").rect();
    assert!(reason.top() < other.top(), "the AI's pick is shown first");
    // 모두 봤으니 다시 묻지 않는다.
    assert!(disabled(&harness, "AI로 다시 고르기"));

    // 보낸 것: 후보마다 JPEG 세 장과 그 구간의 대사. 파일 이름과 경로는 없다.
    let sent = fake.claude_requests();
    assert_eq!(sent.len(), 3, "one held and cancelled, then one per candidate");
    for body in &sent[1..] {
        assert_eq!(body["model"], "claude-opus-5-5");
        let content = body["messages"][0]["content"].as_array().unwrap();
        let images: Vec<&str> = content
            .iter()
            .filter(|b| b["type"] == "image")
            .map(|b| b["source"]["data"].as_str().unwrap())
            .collect();
        assert_eq!(images.len(), 3);
        assert!(images.iter().all(|d| d.starts_with("/9j/")), "JPEG pictures");
        let json = body.to_string();
        assert!(!json.contains("두 장면") && !json.contains(&*dir.path().to_string_lossy()));
    }
    let texts: Vec<String> = sent[1..]
        .iter()
        .map(|b| b["messages"][0]["content"][3]["text"].as_str().unwrap().to_string())
        .collect();
    assert!(
        texts
            .iter()
            .any(|t| t.contains("고양이가 피아노를 칩니다") && !t.contains("회색"))
    );
    assert!(
        texts
            .iter()
            .any(|t| t.contains("그냥 회색 화면이에요") && !t.contains("고양이"))
    );

    // 만든 세로 쇼츠만 "유튜브에 올리기"가 있다. 누르면 그 시퀀스를 열고 AI의 제목 제안으로 올리기 창을 연다.
    assert!(harness.query_by_label("유튜브에 올리기").is_none());
    press_first(&mut harness, "세로 쇼츠 만들기");
    let first = harness.state().project().active_sequence().unwrap();
    harness
        .get_all_by_role_and_label(Role::Button, "세로 쇼츠 만들기")
        .nth(1)
        .unwrap()
        .click();
    steps(&mut harness, 3);
    let second = harness.state().project().active_sequence().unwrap();
    assert_ne!(first, second);
    assert_eq!(
        harness
            .get_all_by_role_and_label(Role::Button, "유튜브에 올리기")
            .count(),
        2
    );
    press_first(&mut harness, "유튜브에 올리기");
    assert!(harness.state().is_youtube_dialog_open());
    assert_eq!(harness.state().project().active_sequence(), Some(first));
    let field = |role: Role, label: &str| {
        harness
            .get_by_role_and_label(role, label)
            .value()
            .unwrap_or_default()
            .to_string()
    };
    assert_eq!(field(Role::TextInput, "제목"), CAT_TITLE);
    assert_eq!(field(Role::MultilineTextInput, "설명"), "#Shorts");
}

#[test]
fn the_window_says_so_when_the_project_has_no_video() {
    let mut harness = common::harness(common::services());
    harness.step();
    menu(&mut harness, &["쇼츠", "쇼츠 후보 찾기…"]);
    assert!(!harness.state().shorts_busy());
    harness.get_by_label("프로젝트에 영상이 없습니다. 영상을 먼저 가져오세요.");
}

/// 받아쓰기 요청에 40~70초를 쉬지 않고 말한 대본(0.5초마다 낱말 하나)을 주는 가짜 OpenAI. 네트워크는 쓰지 않는다.
struct Heard;

impl Http for Heard {
    fn send(&self, request: &Request, _: &AtomicBool) -> Result<Response, HttpError> {
        assert!(request.url.ends_with("/audio/transcriptions"), "{}", request.url);
        let said = [
            "안녕하세요",
            "여러분",
            "오늘은",
            "쇼츠를",
            "보겠습니다",
            "정말",
            "빠르게",
            "만들어요.",
        ];
        let words: Vec<String> = (0..60)
            .map(|k| {
                let start = 40.0 + 0.5 * k as f64;
                let word = said[k % said.len()];
                format!(r#"{{"word":"{word}","start":{start:.1},"end":{:.1}}}"#, start + 0.4)
            })
            .collect();
        let body = format!(r#"{{"language":"korean","words":[{}]}}"#, words.join(","));
        Ok(Response {
            status: 200,
            body: body.into_bytes(),
        })
    }
}

/// 첫 후보의 "자막 넣기" 확인란: (누를 수 있는지, 켜졌는지).
fn captions_box(harness: &Harness<'static, KatarinaApp>) -> (bool, bool) {
    let node = harness
        .get_all_by_role_and_label(Role::CheckBox, "자막 넣기")
        .next()
        .expect("a captions checkbox");
    let node = node.accesskit_node();
    (!node.is_disabled(), node.toggled() == Some(Toggled::True))
}

#[test]
fn captions_are_added_when_the_source_has_a_transcript_and_the_box_is_on() {
    let dir = tempfile::tempdir().unwrap();
    let movie = dir.path().join("강연.mp4");
    make_movie(&movie);
    let mut queue = Some(movie);
    let keys = Arc::new(MemoryKeys::default());
    keys.set(Provider::OpenAi, "sk-test-0000").unwrap();
    let mut harness = common::harness(Services {
        pick_import: Box::new(move || queue.take()),
        keys,
        http: Arc::new(Heard),
        ..common::services()
    });
    harness.set_size(eframe::egui::vec2(1280.0, 900.0));
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
    wait(&mut harness, "importing", |app| app.project().assets().len() == 1);
    steps(&mut harness, 2);
    let asset = harness.state().project().assets()[0].id;
    menu(&mut harness, &["쇼츠", "쇼츠 후보 찾기…"]);
    wait(&mut harness, "finding shorts", |app| !app.shorts_busy());
    steps(&mut harness, 2);

    // 대본이 없으면 "자막 넣기"는 꺼진 채 누를 수 없고, 올려 두면 받아쓰기를 먼저 하라고 알린다.
    assert_eq!(captions_box(&harness), (false, false));
    common::check_names(&harness);
    let at = harness
        .get_all_by_role_and_label(Role::CheckBox, "자막 넣기")
        .next()
        .unwrap()
        .rect()
        .center();
    harness.hover_at(at);
    steps(&mut harness, 30);
    harness.get_by_label("자막을 넣으려면 먼저 AI ▸ 받아쓰기로 대본을 만드세요.");
    press_first(&mut harness, "세로 쇼츠 만들기");
    let seq = harness.state().project().sequence().unwrap();
    assert!(seq.caption_tracks().is_empty());

    // 받아쓰면 켜진 채로 누를 수 있고, 만든 쇼츠에 그 구간의 자막이 들어간다.
    menu(&mut harness, &["AI", "받아쓰기"]);
    wait(&mut harness, "transcribing", |app| {
        !app.is_transcribing() && app.project().transcript(asset).is_some()
    });
    steps(&mut harness, 3);
    assert_eq!(captions_box(&harness), (true, true));
    press_first(&mut harness, "세로 쇼츠 만들기");
    let project = harness.state().project();
    assert_eq!(project.history().last().unwrap().label, "세로 쇼츠 만들기");
    let seq = project.sequence().unwrap();
    assert_eq!(seq.name, "강연.mp4 쇼츠 2");
    let track = &seq.caption_tracks()[0];
    assert!(track.captions().len() > 3, "{:?}", track.captions());
    assert!(track.captions().iter().all(|c| c.end().0 <= seq.duration()));

    // 내보낼 때 새기는 그림(번인)은 1080×1920 화면의 아래쪽 가운데에 그려지고, 아래 20 %와 오른쪽 15 %는 빈다.
    for c in track.captions() {
        let b = katarina_app::captions::burn(&[(c.text.clone(), track.style.clone())], 1080, 1920).expect("drawn");
        let inked = |x: u32, y: u32| b.rgba[((y * b.width + x) * 4 + 3) as usize] > 0;
        let columns: Vec<u32> = (0..b.width).filter(|&x| (0..b.height).any(|y| inked(x, y))).collect();
        let rows: Vec<u32> = (0..b.height).filter(|&y| (0..b.width).any(|x| inked(x, y))).collect();
        let right = b.x + columns.last().unwrap() + 1;
        let (top, bottom) = (b.y + rows[0], b.y + rows.last().unwrap() + 1);
        assert!(right <= 1080 * 85 / 100, "{:?} reaches x = {right}", c.text);
        assert!(
            top >= 1920 / 2 && bottom <= 1920 * 80 / 100,
            "{:?} spans y = {top}..{bottom}",
            c.text
        );
    }

    // 끄면 자막 없이 만든다(이 설정은 다른 후보에도 같다).
    harness
        .get_all_by_role_and_label(Role::CheckBox, "자막 넣기")
        .next()
        .unwrap()
        .click();
    steps(&mut harness, 3);
    assert_eq!(captions_box(&harness), (true, false));
    press_first(&mut harness, "세로 쇼츠 만들기");
    let seq = harness.state().project().sequence().unwrap();
    assert_eq!(seq.name, "강연.mp4 쇼츠 3");
    assert!(seq.caption_tracks().is_empty());
}
