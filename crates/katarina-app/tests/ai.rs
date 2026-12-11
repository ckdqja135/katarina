//! AI 메뉴: AI 설정(키는 키체인에만, 끝 네 글자만 보인다), 받아쓰기(가짜 OpenAI·OpenRouter 응답, 대본 탭, 프로젝트에
//! 저장), 키가 없을 때의 안내, HTTP 오류 문장, 취소, 대본으로 자막 만들기, 추임새 제거(목록만·가짜 Claude 판단·
//! 거절이면 목록으로), 일시 정지 구간 제거, 각 편집의 되돌리기, 화자 구분과 화자 이름 바꾸기, 가져올 때 자동
//! 받아쓰기. 실제 키체인과 네트워크는 쓰지 않는다.

mod common;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::ai::{Body, Http, HttpError, KeyStore, MemoryKeys, Part, Provider, Request, Response};
use katarina_app::{KatarinaApp, MessageKind, Services};
use katarina_core::{Project, SeqFrame};
use katarina_testkit::{self as kit, ClipSpec};

/// 가짜 키. 실제 키는 쓰지 않는다.
const KEY: &str = "sk-test-0000";

/// 받은 요청(키가 든 머리글까지).
#[derive(Clone, Debug)]
struct Seen {
    url: String,
    headers: Vec<(String, String)>,
    json: Option<String>,
    form: Vec<(String, String)>,
    /// 올린 파일과, 요청할 때 그 파일이 있었는지.
    file: Option<(PathBuf, bool)>,
}

type Answer = Result<Response, HttpError>;

/// 정해 둔 응답을 차례로 주는 전송.
#[derive(Default)]
struct Fake {
    answers: Mutex<VecDeque<Answer>>,
    seen: Mutex<Vec<Seen>>,
    /// 켜면 취소될 때까지 기다린다.
    hold: AtomicBool,
}

impl Fake {
    fn answering(answers: Vec<Answer>) -> Arc<Self> {
        Arc::new(Self {
            answers: Mutex::new(answers.into()),
            ..Self::default()
        })
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
}

impl Http for Fake {
    fn send(&self, request: &Request, cancel: &AtomicBool) -> Result<Response, HttpError> {
        let mut seen = Seen {
            url: request.url.clone(),
            headers: request.headers.clone(),
            json: None,
            form: Vec::new(),
            file: None,
        };
        match &request.body {
            Body::Json(json) => seen.json = Some(json.clone()),
            Body::Form(parts) => {
                for part in parts {
                    match part {
                        Part::Text { name, value } => seen.form.push((name.clone(), value.clone())),
                        Part::File { path, .. } => seen.file = Some((path.clone(), path.is_file())),
                    }
                }
            }
        }
        self.seen.lock().unwrap().push(seen);
        if self.hold.load(Ordering::Acquire) {
            while !cancel.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
            }
            return Err(HttpError::Cancelled);
        }
        self.answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Err(HttpError::Failed("no answer left".into())))
    }
}

fn ok(body: &str) -> Answer {
    Ok(Response {
        status: 200,
        body: body.as_bytes().to_vec(),
    })
}

fn status(code: u16, body: &str) -> Answer {
    Ok(Response {
        status: code,
        body: body.as_bytes().to_vec(),
    })
}

/// 12초 클립의 받아쓰기(OpenAI verbose_json): 2.2–5.0초를 쉬고, 추임새 "음"·"uh", 뜻이 갈리는 "그"·"진짜".
const HEARD: &str = r#"{"task":"transcribe","language":"korean","duration":12.0,
  "text":"안녕하세요 음 오늘은 그 날씨가 좋네요. uh 진짜 좋아요",
  "words":[
    {"word":"안녕하세요","start":0.5,"end":1.2},
    {"word":"음","start":1.3,"end":1.6},
    {"word":"오늘은","start":1.7,"end":2.2},
    {"word":"그","start":5.0,"end":5.2},
    {"word":"날씨가","start":5.3,"end":5.9},
    {"word":"좋네요.","start":6.0,"end":6.8},
    {"word":"uh","start":7.0,"end":7.3},
    {"word":"진짜","start":7.4,"end":7.7},
    {"word":"좋아요","start":7.8,"end":8.4}
  ],
  "segments":[{"id":0,"seek":0,"start":0.5,"end":8.4,"text":"안녕하세요 음 오늘은 그 날씨가 좋네요. uh 진짜 좋아요"}]}"#;

struct Editor {
    harness: Harness<'static, KatarinaApp>,
    keys: Arc<MemoryKeys>,
    /// 파일 ▸ 가져오기가 고를 파일들(차례로).
    imports: Arc<Mutex<VecDeque<PathBuf>>>,
    dir: tempfile::TempDir,
}

impl Editor {
    fn app(&self) -> &KatarinaApp {
        self.harness.state()
    }

    fn steps(&mut self, n: usize) {
        for _ in 0..n {
            self.harness.step();
        }
    }

    /// 반영된 편집 단계(되돌린 단계는 뺀다).
    fn labels(&self) -> Vec<&'static str> {
        self.app()
            .project()
            .history()
            .iter()
            .filter(|h| h.applied)
            .map(|h| h.label)
            .collect()
    }

    fn message(&self) -> (MessageKind, String) {
        let m = self.app().message().expect("a message");
        (m.kind, m.text.clone())
    }

    fn menu(&mut self, path: &[&str]) {
        for name in path {
            let with_shortcut = format!("{name} ");
            self.harness
                .get_all_by_role(Role::Button)
                .find(|node| {
                    node.accesskit_node()
                        .label()
                        .is_some_and(|label| label == *name || label.starts_with(&with_shortcut))
                })
                .unwrap_or_else(|| panic!("no menu item {name:?}"))
                .click();
            self.steps(2);
        }
        self.steps(2);
    }

    fn click(&mut self, label: &str) {
        self.harness.get_by_label(label).click();
        self.steps(3);
    }

    fn until(&mut self, what: &str, done: impl Fn(&KatarinaApp) -> bool) {
        let started = Instant::now();
        while !done(self.app()) {
            self.harness.step();
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "timed out waiting for {what}: {:?}",
                self.app().message()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        self.steps(3);
    }

    fn transcribe(&mut self) {
        self.menu(&["AI", "받아쓰기"]);
        self.until("transcription", |a| !a.is_transcribing());
    }

    fn undo(&mut self) {
        self.harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        self.steps(3);
    }

    /// 누를 수 있는 것이든 글이든 이 글을 품은 화면 요소가 있는지(키가 새어 나오지 않는지 볼 때).
    fn shows(&self, text: &str) -> bool {
        self.harness
            .query_all_by(|node| {
                node.label().is_some_and(|l| l.contains(text)) || node.value().is_some_and(|v| v.contains(text))
            })
            .next()
            .is_some()
    }

    /// `KATARINA_UI_SCREENSHOTS`가 있으면 창을 그려 `ui-screenshots/ai-{name}.png`로 남긴다.
    fn screenshot(&mut self, name: &str) {
        if std::env::var_os("KATARINA_UI_SCREENSHOTS").is_some() {
            let shots = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-screenshots");
            std::fs::create_dir_all(&shots).unwrap();
            self.harness
                .render()
                .unwrap()
                .save(shots.join(format!("ai-{name}.png")))
                .unwrap();
        }
    }

    /// AI 설정 창에서 확인란 하나를 켜거나 끄고, 켜졌는지 돌려준다.
    fn toggle_setting(&mut self, label: &str) -> bool {
        self.menu(&["AI", "AI 설정…"]);
        let on = |e: &Self| {
            e.harness
                .get_by_role_and_label(Role::CheckBox, label)
                .accesskit_node()
                .toggled()
                == Some(eframe::egui::accesskit::Toggled::True)
        };
        let before = on(self);
        self.harness.get_by_role_and_label(Role::CheckBox, label).click();
        self.steps(2);
        let after = on(self);
        assert_ne!(before, after, "{label}");
        self.click("닫기");
        after
    }

    /// 파일 ▸ 가져오기로 `path`를 가져오고 끝날 때까지 기다린다.
    fn import(&mut self, path: &std::path::Path) {
        let before = self.app().project().assets().len();
        self.imports.lock().unwrap().push_back(path.to_path_buf());
        self.harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
        self.until("the import", |a| a.project().assets().len() > before);
    }

    /// 창 ▸ 미디어 브라우저에서 `folder`를 골라 그 안의 파일들을 한 번에(빈으로) 가져온다.
    fn import_folder(&mut self, folder: &std::path::Path) {
        let before = self.app().project().assets().len();
        self.menu(&["창", "미디어 브라우저"]);
        let path = self.harness.get_by_role_and_label(Role::TextInput, "경로");
        path.click();
        self.steps(1);
        self.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
        self.steps(1);
        let parent = folder.parent().unwrap().to_string_lossy().into_owned();
        self.harness
            .get_by_role_and_label(Role::TextInput, "경로")
            .type_text(&parent);
        self.steps(1);
        self.harness.key_press(Key::Enter);
        self.steps(3);
        // 항목이 패널보다 넓을 수 있으므로 왼쪽 끝 가까이를 누른다.
        let name = folder.file_name().unwrap().to_string_lossy().into_owned();
        let rect = self.harness.get_by_role_and_label(Role::ListItem, &name).rect();
        let at = eframe::egui::pos2(rect.left() + 40.0, rect.center().y);
        self.harness.hover_at(at);
        self.steps(1);
        for pressed in [true, false] {
            self.harness.event(eframe::egui::Event::PointerButton {
                pos: at,
                button: eframe::egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
            self.steps(1);
        }
        self.steps(2);
        self.menu(&["파일", "미디어 브라우저에서 가져오기"]);
        self.until("the folder import", |a| a.project().assets().len() > before);
    }

    /// 프로젝트 항목 `i`(가져온 차례)의 대본 낱말 수.
    fn transcribed_words(&self, i: usize) -> Option<usize> {
        let p = self.app().project();
        p.transcript(p.assets()[i].id).map(|t| t.words.len())
    }
}

/// 12초 영상(소리 있음)을 가져온 편집 화면. `keys`의 곳에는 가짜 키가 들어 있다.
fn editor(keys: &[Provider], http: Arc<dyn Http>) -> Editor {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("인터뷰.mp4");
    kit::make_clip(&kit::tools(), &source, &ClipSpec::standard());
    let store = Arc::new(MemoryKeys::default());
    for p in keys {
        store.set(*p, KEY).unwrap();
    }
    let imports = Arc::new(Mutex::new(VecDeque::from([source])));
    let queue = imports.clone();
    let services = Services {
        pick_import: Box::new(move || queue.lock().unwrap().pop_front()),
        keys: store.clone(),
        http,
        ..common::services()
    };
    let mut harness = common::harness(services);
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
    let started = Instant::now();
    while harness.state().project().duration() == 0 {
        harness.step();
        assert!(started.elapsed() < Duration::from_secs(20), "the clip did not load");
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut e = Editor {
        harness,
        keys: store,
        imports,
        dir,
    };
    e.steps(3);
    e
}

#[test]
fn ai_settings_keep_keys_in_the_keychain_and_show_only_their_tail() {
    let mut e = editor(&[], Fake::answering(Vec::new()));
    // AI 메뉴는 창 메뉴 앞에 있다.
    let titles: Vec<&str> = katarina_app::menu::MENUS.iter().map(|m| m.title).collect();
    let ai = titles.iter().position(|t| *t == "AI").unwrap();
    assert_eq!(titles[ai + 1], "창");
    e.menu(&["AI", "AI 설정…"]);
    e.harness.get_by_label("키는 이 컴퓨터의 키체인에만 저장됩니다.");
    common::check_names(&e.harness);
    // 키가 없으면 받아쓰기에 쓸 곳이 없다.
    assert!(e.shows("키를 먼저 넣으세요"));
    assert!(e.harness.get_by_label("OpenAI 키 저장").accesskit_node().is_disabled());

    e.harness.get_by_label("OpenAI 키").click();
    e.steps(2);
    e.harness.get_by_label("OpenAI 키").type_text(KEY);
    e.steps(2);
    e.click("OpenAI 키 저장");
    assert_eq!(e.keys.get(Provider::OpenAi).unwrap().as_deref(), Some(KEY));
    e.harness.get_by_label("OpenAI 키 ••••0000");
    assert!(!e.shows("sk-test"), "the key must not be shown");
    // 키를 넣은 곳이 받아쓰기에 쓸 곳이 된다.
    assert_eq!(
        e.harness
            .get_by_role_and_label(Role::ComboBox, "받아쓰기에 쓸 곳")
            .accesskit_node()
            .value()
            .as_deref(),
        Some("OpenAI")
    );
    e.screenshot("settings");

    // 지우면 키체인에서도 지워진다.
    e.click("OpenAI 키 지우기");
    assert_eq!(e.keys.get(Provider::OpenAi).unwrap(), None);
    e.harness.get_by_label("OpenAI 키");
    // 짧거나 이상한 키는 받지 않는다.
    e.harness.get_by_label("Claude 키").click();
    e.steps(2);
    e.harness.get_by_label("Claude 키").type_text("abc");
    e.steps(2);
    e.click("Claude 키 저장");
    assert_eq!(e.keys.get(Provider::Claude).unwrap(), None);
    e.harness.get_by_label("키가 너무 짧습니다.");
    e.click("닫기");
    assert!(e.harness.query_by_label("AI 설정").is_none());
}

#[test]
fn without_a_key_transcription_asks_for_one_and_opens_ai_settings() {
    let fake = Fake::answering(Vec::new());
    // Claude 키만으로는 받아쓸 수 없다.
    let mut e = editor(&[Provider::Claude], fake.clone());
    e.menu(&["AI", "받아쓰기"]);
    assert!(!e.app().is_transcribing());
    e.harness.get_by_label("API 키가 필요합니다");
    common::check_names(&e.harness);
    e.click("AI 설정 열기");
    e.harness.get_by_label("키는 이 컴퓨터의 키체인에만 저장됩니다.");
    e.harness.get_by_label("Claude 키 ••••0000");
    assert!(fake.seen().is_empty());
    assert_eq!(e.labels(), ["가져오기"]);
}

#[test]
fn openai_transcription_fills_the_transcript_tab_and_is_saved_with_the_project() {
    let fake = Fake::answering(vec![ok(HEARD)]);
    let mut e = editor(&[Provider::OpenAi], fake.clone());
    e.transcribe();
    let (kind, text) = e.message();
    assert_eq!(
        (kind, text.as_str()),
        (MessageKind::Success, "받아쓰기를 마쳤습니다: 낱말 9개.")
    );
    assert_eq!(e.labels(), ["가져오기", "받아쓰기"]);

    // 요청: OpenAI의 받아쓰기, 가짜 키는 머리글에만, 앱이 지은 FLAC 조각 하나.
    let seen = fake.seen();
    assert_eq!(seen.len(), 1);
    let r = &seen[0];
    assert_eq!(r.url, "https://api.openai.com/v1/audio/transcriptions");
    assert_eq!(r.headers, [("Authorization".to_string(), format!("Bearer {KEY}"))]);
    let field = |name: &str| {
        r.form
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(field("model"), ["whisper-1"]);
    assert_eq!(field("response_format"), ["verbose_json"]);
    assert_eq!(field("timestamp_granularities[]"), ["word", "segment"]);
    assert_eq!(field("language"), ["ko"]);
    let (chunk, existed) = r.file.clone().expect("an upload");
    assert!(existed);
    assert_eq!(chunk.file_name().unwrap(), "chunk-001.flac");
    // 다 쓴 조각은 지운다.
    assert!(!chunk.parent().unwrap().exists());

    // 텍스트 패널의 대본 탭에 낱말이 보이고, 낱말을 누르면 재생 헤드가 그 낱말로 간다.
    let tab = e.harness.get_by_role_and_label(Role::Tab, "대본");
    assert_eq!(
        tab.accesskit_node().toggled(),
        Some(eframe::egui::accesskit::Toggled::True)
    );
    e.harness.get_by_label("날씨가");
    common::check_names(&e.harness);
    e.screenshot("transcript");
    e.click("날씨가");
    let rate = e.app().project().sequence().unwrap().frame_rate();
    assert_eq!(
        e.app().project().playhead(),
        SeqFrame((5.3 * rate.as_f64()).floor() as i64)
    );

    // 프로젝트 파일에 남는다.
    let back = Project::from_json(&e.app().project().to_json()).unwrap();
    assert_eq!(back.sequence_words(), e.app().project().sequence_words());
    assert_eq!(back.sequence_words().len(), 9);

    // 되돌리면 대본이 없다.
    e.undo();
    assert!(e.app().project().sequence_words().is_empty());
    e.harness.get_by_label("시퀀스 받아쓰기");
}

#[test]
fn openrouter_segments_without_words_are_spread_and_said_so() {
    let answer = r#"{"text":"하나 둘 셋","segments":[{"id":0,"start":1.0,"end":2.0,"text":"하나 둘 셋"}]}"#;
    let fake = Fake::answering(vec![ok(answer)]);
    let mut e = editor(&[Provider::OpenRouter], fake.clone());
    e.transcribe();
    let (kind, text) = e.message();
    assert_eq!(kind, MessageKind::Success);
    assert!(text.contains("문장 시각을 낱말에 나눠 맞췄습니다"), "{text}");
    let r = &fake.seen()[0];
    assert_eq!(r.url, "https://openrouter.ai/api/v1/audio/transcriptions");
    assert!(
        r.form
            .contains(&("model".to_string(), "openai/whisper-large-v3".to_string()))
    );
    let words = e.app().project().sequence_words();
    assert_eq!(
        words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(),
        ["하나", "둘", "셋"]
    );
}

#[test]
fn http_errors_are_explained_without_the_key_and_change_nothing() {
    let unauthorized = format!(r#"{{"error":{{"message":"Incorrect API key provided: {KEY}"}}}}"#);
    let fake = Fake::answering(vec![
        status(401, &unauthorized),
        status(429, r#"{"error":{"message":"Rate limit reached"}}"#),
        Err(HttpError::Offline),
    ]);
    let mut e = editor(&[Provider::OpenAi], fake);
    for expected in ["키를 확인하세요", "한도", "인터넷 연결을 확인하세요"] {
        e.transcribe();
        let (kind, text) = e.message();
        assert_eq!(kind, MessageKind::Error, "{text}");
        assert!(text.contains(expected), "{text}");
        assert!(!text.contains("sk-test"), "{text}");
        assert_eq!(e.labels(), ["가져오기"]);
    }
}

#[test]
fn cancelling_a_transcription_changes_nothing() {
    let fake = Fake::answering(Vec::new());
    fake.hold.store(true, Ordering::Release);
    let mut e = editor(&[Provider::OpenAi], fake.clone());
    e.menu(&["AI", "받아쓰기"]);
    e.until("the upload", |_| !fake.seen().is_empty());
    assert!(e.app().is_transcribing());
    e.click("받아쓰기 취소");
    e.until("the cancel", |a| !a.is_transcribing());
    assert_eq!(
        e.message(),
        (
            MessageKind::Info,
            "받아쓰기를 취소했습니다. 아무것도 바뀌지 않았습니다.".to_string()
        )
    );
    assert_eq!(e.labels(), ["가져오기"]);
    let (chunk, _) = fake.seen()[0].file.clone().unwrap();
    assert!(!chunk.parent().unwrap().exists());
}

#[test]
fn captions_pauses_and_list_fillers_come_from_the_transcript_in_one_step_each() {
    let fake = Fake::answering(vec![ok(HEARD)]);
    let mut e = editor(&[Provider::OpenAi], fake);
    e.transcribe();
    let full = e.app().project().duration();

    // 대본으로 자막 만들기: 새 자막 트랙 하나.
    e.menu(&["AI", "대본으로 자막 만들기"]);
    assert_eq!(e.labels().last(), Some(&"대본으로 자막 만들기"));
    let tracks = e.app().project().sequence().unwrap().caption_tracks().to_vec();
    assert_eq!(tracks.len(), 1);
    let texts: Vec<&str> = tracks[0].captions().iter().map(|c| c.text.as_str()).collect();
    assert_eq!(texts, ["안녕하세요 음 오늘은", "그 날씨가 좋네요. uh 진짜 좋아요"]);
    e.undo();
    assert!(e.app().project().sequence().unwrap().caption_tracks().is_empty());

    // 추임새 제거(판단에 쓸 곳 없음): 정해진 목록의 "음"과 "uh"만.
    e.menu(&["AI", "추임새 제거"]);
    assert_eq!(e.labels().last(), Some(&"추임새 제거"));
    assert_eq!(e.message().1, "추임새 2개를 지웠습니다.");
    let words: Vec<String> = e
        .app()
        .project()
        .sequence_words()
        .iter()
        .map(|w| w.text.clone())
        .collect();
    assert_eq!(
        words,
        ["안녕하세요", "오늘은", "그", "날씨가", "좋네요.", "진짜", "좋아요"]
    );
    assert!(e.app().project().duration() < full);
    e.undo();
    assert_eq!(e.app().project().duration(), full);

    // 일시 정지 구간 제거: 2.2–5.0초 쉼만(양쪽 0.15초를 남긴다).
    e.menu(&["AI", "일시 정지 구간 제거"]);
    assert_eq!(e.labels().last(), Some(&"일시 정지 구간 제거"));
    let rate = e.app().project().sequence().unwrap().frame_rate().as_f64();
    let removed = (full - e.app().project().duration()) as f64 / rate;
    assert!((removed - 2.5).abs() < 0.1, "{removed}");
    let words = e.app().project().sequence_words();
    let gap = (words[3].start.0 - words[2].end.0) as f64 / katarina_core::TICKS_PER_SECOND as f64;
    assert!((gap - 0.3).abs() < 0.05, "{gap}");
    e.undo();
    assert_eq!(e.app().project().duration(), full);
    assert_eq!(e.labels().last(), Some(&"받아쓰기"));
}

/// 추임새 판단에 Claude를 고른다(AI 설정 창에서).
fn choose_claude(e: &mut Editor) {
    e.menu(&["AI", "AI 설정…"]);
    e.harness
        .get_by_role_and_label(Role::ComboBox, "추임새 판단에 쓸 곳")
        .click();
    e.steps(3);
    let claude = e
        .harness
        .get_all_by_label("Claude")
        .find(|n| n.accesskit_node().role() != Role::Label)
        .expect("a Claude choice");
    claude.click();
    e.steps(3);
    e.click("닫기");
}

#[test]
fn claude_judges_the_words_that_are_only_sometimes_fillers() {
    let claude = |text: &str| {
        let body = serde_json::json!({
            "id": "msg_test", "type": "message", "role": "assistant", "stop_reason": "end_turn",
            "content": [{"type": "text", "text": text}]
        });
        ok(&body.to_string())
    };
    // "그"(3)는 추임새, "진짜"(7)는 아니다. 후보가 아닌 0번은 버린다.
    let fake = Fake::answering(vec![ok(HEARD), claude(r#"{"fillers":[3,0]}"#)]);
    let mut e = editor(&[Provider::OpenAi, Provider::Claude], fake.clone());
    e.transcribe();
    choose_claude(&mut e);
    e.menu(&["AI", "추임새 제거"]);
    e.until("the judgement", |a| !a.is_judging_fillers());
    assert_eq!(e.labels().last(), Some(&"추임새 제거"));
    assert_eq!(
        e.message(),
        (MessageKind::Success, "추임새 3개를 지웠습니다.".to_string())
    );
    let words: Vec<String> = e
        .app()
        .project()
        .sequence_words()
        .iter()
        .map(|w| w.text.clone())
        .collect();
    assert_eq!(words, ["안녕하세요", "오늘은", "날씨가", "좋네요.", "진짜", "좋아요"]);

    // 보낸 것: 키는 머리글에만, 낱말과 후보 번호만.
    let r = fake.seen().pop().unwrap();
    assert_eq!(r.url, "https://api.anthropic.com/v1/messages");
    let header = |name: &str| r.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
    assert_eq!(header("x-api-key"), Some(KEY));
    assert_eq!(header("anthropic-version"), Some("2026-10-21"));
    let json = r.json.unwrap();
    assert!(!json.contains(KEY));
    let body: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(body["model"], "claude-opus-5-5");
    let prompt = body["messages"][0]["content"].as_str().unwrap();
    assert!(
        prompt.contains("3\t그") && prompt.contains("Candidate indices: 3, 7"),
        "{prompt}"
    );
    assert!(!prompt.contains("인터뷰"), "no file names: {prompt}");
    e.undo();
    assert_eq!(e.app().project().sequence_words().len(), 9);
}

#[test]
fn a_refusing_judge_falls_back_to_the_fixed_list() {
    let refusal = serde_json::json!({
        "id": "msg_test", "type": "message", "role": "assistant", "stop_reason": "refusal",
        "content": []
    });
    let fake = Fake::answering(vec![ok(HEARD), ok(&refusal.to_string())]);
    let mut e = editor(&[Provider::OpenAi, Provider::Claude], fake);
    e.transcribe();
    choose_claude(&mut e);
    e.menu(&["AI", "추임새 제거"]);
    e.until("the judgement", |a| !a.is_judging_fillers());
    assert_eq!(e.labels().last(), Some(&"추임새 제거"));
    let (kind, text) = e.message();
    assert_eq!(kind, MessageKind::Info);
    assert!(
        text.starts_with("추임새 2개를 지웠습니다.") && text.contains("거절"),
        "{text}"
    );
    let words: Vec<String> = e
        .app()
        .project()
        .sequence_words()
        .iter()
        .map(|w| w.text.clone())
        .collect();
    assert_eq!(
        words,
        ["안녕하세요", "오늘은", "그", "날씨가", "좋네요.", "진짜", "좋아요"]
    );
}

/// 화자를 구분한 OpenRouter 받아쓰기: 낱말마다 화자 번호와 이름표.
const DIARIZED: &str = r#"{"text":"안녕하세요 반갑습니다 네 저도요 좋아요","language":"ko","duration":12.0,
  "words":[
    {"word":"안녕하세요","start":0.5,"end":1.2,"speaker":0,"speaker_label":"speaker_0"},
    {"word":"반갑습니다","start":1.3,"end":2.0,"speaker":0,"speaker_label":"speaker_0"},
    {"word":"네","start":3.0,"end":3.3,"speaker":1,"speaker_label":"speaker_1"},
    {"word":"저도요","start":3.4,"end":4.0,"speaker":1,"speaker_label":"speaker_1"},
    {"word":"좋아요","start":5.0,"end":5.6,"speaker":0,"speaker_label":"speaker_0"}
  ]}"#;

/// 보는 시퀀스의 낱말마다 화자.
fn speakers(e: &Editor) -> Vec<Option<String>> {
    e.app()
        .project()
        .sequence_words()
        .into_iter()
        .map(|w| w.speaker)
        .collect()
}

fn named(names: &[&str]) -> Vec<Option<String>> {
    names.iter().map(|n| Some(n.to_string())).collect()
}

#[test]
fn diarized_openrouter_speakers_show_in_the_transcript_tab_and_can_be_renamed() {
    let fake = Fake::answering(vec![ok(DIARIZED)]);
    let mut e = editor(&[Provider::OpenRouter], fake.clone());
    // 처음은 꺼져 있다.
    assert!(e.toggle_setting("화자 구분"));
    e.transcribe();
    assert_eq!(e.message().0, MessageKind::Success);
    let r = &fake.seen()[0];
    assert!(r.form.contains(&("diarize".to_string(), "true".to_string())), "{r:?}");
    assert!(
        r.form
            .contains(&("response_format".to_string(), "verbose_json".to_string()))
    );
    assert_eq!(speakers(&e), named(&["화자 1", "화자 1", "화자 2", "화자 2", "화자 1"]));

    // 문단 머리마다 화자: 화자가 바뀌는 곳에서 문단이 나뉜다.
    assert_eq!(e.harness.get_all_by_label("화자 이름 바꾸기: 화자 1").count(), 2);
    assert_eq!(e.harness.get_all_by_label("화자 이름 바꾸기: 화자 2").count(), 1);
    common::check_names(&e.harness);

    // 화자 2의 이름을 바꾼다: 그 화자의 낱말 모두, 한 단계.
    e.click("화자 이름 바꾸기: 화자 2");
    e.harness.get_by_label("화자 이름").click();
    e.steps(1);
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    e.steps(1);
    e.harness.get_by_label("화자 이름").type_text("게스트");
    e.steps(2);
    common::check_names(&e.harness);
    e.screenshot("rename-speaker");
    e.click("바꾸기");
    assert!(e.harness.query_by_label("화자 이름").is_none());
    assert_eq!(e.labels(), ["가져오기", "받아쓰기", "화자 이름 바꾸기"]);
    assert_eq!(speakers(&e), named(&["화자 1", "화자 1", "게스트", "게스트", "화자 1"]));
    e.harness.get_by_label("화자 이름 바꾸기: 게스트");

    // 프로젝트 파일에 남는다.
    let back = Project::from_json(&e.app().project().to_json()).unwrap();
    assert_eq!(back.sequence_words(), e.app().project().sequence_words());

    // 되돌리면 옛 이름이다.
    e.undo();
    assert_eq!(e.labels(), ["가져오기", "받아쓰기"]);
    assert_eq!(speakers(&e), named(&["화자 1", "화자 1", "화자 2", "화자 2", "화자 1"]));
}

#[test]
fn openai_diarization_uses_its_diarize_model_and_spreads_segment_times() {
    let answer = r#"{"task":"transcribe","duration":12.0,"text":"하나 둘 셋","segments":[
        {"type":"transcript.text.segment","id":"seg_0","start":1.0,"end":2.0,"text":"하나 둘","speaker":"A"},
        {"type":"transcript.text.segment","id":"seg_1","start":3.0,"end":4.0,"text":"셋","speaker":"B"}]}"#;
    let fake = Fake::answering(vec![ok(answer)]);
    let mut e = editor(&[Provider::OpenAi], fake.clone());
    assert!(e.toggle_setting("화자 구분"));
    e.transcribe();
    let (kind, text) = e.message();
    assert_eq!(kind, MessageKind::Success);
    assert!(text.contains("문장 시각을 낱말에 나눠 맞췄습니다"), "{text}");
    let r = &fake.seen()[0];
    let field = |name: &str| {
        r.form
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(field("model"), ["gpt-4o-transcribe-diarize"]);
    assert_eq!(field("response_format"), ["diarized_json"]);
    assert_eq!(field("chunking_strategy"), ["auto"]);
    assert!(field("timestamp_granularities[]").is_empty());
    assert_eq!(speakers(&e), named(&["화자 1", "화자 1", "화자 2"]));
    let source = e.app().project().transcript(e.app().project().assets()[0].id).unwrap();
    assert_eq!(source.source, "OpenAI:gpt-4o-transcribe-diarize");
}

#[test]
fn auto_transcription_on_import_sends_each_new_item_once() {
    let fake = Fake::answering(vec![ok(HEARD), status(500, ""), ok(HEARD), status(500, "")]);
    let mut e = editor(&[Provider::OpenAi], fake.clone());
    // 처음은 꺼져 있어(아래에서 켠다) 가져와도 보내지 않는다.
    e.steps(5);
    assert!(fake.seen().is_empty());
    assert!(!e.app().is_transcribing());

    assert!(e.toggle_setting("가져올 때 자동 받아쓰기"));
    // 켜면 새로 가져온 소리 있는 항목마다 한 번 보낸다. 패널은 바꾸지 않는다.
    let source = e.dir.path().join("인터뷰.mp4");
    let second = e.dir.path().join("둘째.mp4");
    std::fs::copy(&source, &second).unwrap();
    e.import(&second);
    e.until("the automatic transcription", |a| !a.is_transcribing());
    assert_eq!(fake.seen().len(), 1);
    assert_eq!(e.transcribed_words(1), Some(9));
    assert_eq!(e.transcribed_words(0), None);
    assert_eq!(
        e.message(),
        (
            MessageKind::Success,
            "‘둘째.mp4’을(를) 자동으로 받아썼습니다: 낱말 9개.".to_string()
        )
    );
    assert_eq!(e.labels(), ["가져오기", "가져오기", "받아쓰기"]);

    // 이미 받아쓴 파일을 다시 가져오면 보내지 않는다.
    e.import(&second);
    e.steps(5);
    assert!(!e.app().is_transcribing());
    assert_eq!(fake.seen().len(), 1);
    assert_eq!(e.app().project().assets().len(), 3);

    // 폴더 하나(파일 셋)를 한 번에 가져오면 차례로 하나씩 받아쓴다. 실패한 항목은 알리고 다음 항목으로 간다.
    let folder = e.dir.path().join("촬영");
    std::fs::create_dir(&folder).unwrap();
    for name in ["가.mp4", "나.mp4", "다.mp4"] {
        std::fs::copy(&source, folder.join(name)).unwrap();
    }
    e.import_folder(&folder);
    e.until("the queue", |a| !a.is_transcribing());
    assert_eq!(fake.seen().len(), 4);
    assert_eq!(e.app().project().assets().len(), 6);
    assert_eq!([3, 4, 5].map(|i| e.transcribed_words(i)), [None, Some(9), None]);
    let (kind, text) = e.message();
    assert_eq!(kind, MessageKind::Error);
    assert!(
        text.starts_with("‘다.mp4’을(를) 자동으로 받아쓰지 못했습니다.") && text.contains("HTTP 500"),
        "{text}"
    );
    assert_eq!(
        e.labels(),
        ["가져오기", "가져오기", "받아쓰기", "가져오기", "가져오기", "받아쓰기"]
    );
    assert!(e.harness.query_by_label("API 키가 필요합니다").is_none());
}

#[test]
fn auto_transcription_without_a_transcription_key_does_nothing() {
    let fake = Fake::answering(Vec::new());
    // Claude 키로는 받아쓸 수 없다.
    let mut e = editor(&[Provider::Claude], fake.clone());
    assert!(e.toggle_setting("가져올 때 자동 받아쓰기"));
    let again = e.dir.path().join("다시.mp4");
    std::fs::copy(e.dir.path().join("인터뷰.mp4"), &again).unwrap();
    e.import(&again);
    e.steps(5);
    assert!(!e.app().is_transcribing());
    assert!(fake.seen().is_empty());
    // 키를 달라고 묻지 않는다.
    assert!(e.harness.query_by_label("API 키가 필요합니다").is_none());
    assert_eq!(e.labels(), ["가져오기", "가져오기"]);
}
