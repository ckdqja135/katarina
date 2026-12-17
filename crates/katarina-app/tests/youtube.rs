//! 파일 ▸ 내보내기 ▸ 유튜브 ▸ 현재 작업 영상·외부 영상 파일 내보내기…: Google 로그인(브라우저와 돌아오는 주소), 제목·시청자층을 고르기 전에는
//! 올리지 않기, 시퀀스를 내보내 올린 뒤 영상 주소 보이기. Google은 정해 둔 응답을 주는 가짜로 대신한다.

mod common;

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers, OutputCommand, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::ai::{Exchange, Http, HttpError, Method, Payload, Reply, Request, Response};
use katarina_app::youtube::{MemorySecrets, Secret, SecretStore, Video};
use katarina_app::{KatarinaApp, Services};
use katarina_export::ExportSettings;
use katarina_testkit::{self as kit, ClipSpec};

const CLIENT_ID: &str = "1234-test.apps.googleusercontent.com";
const VIDEO_ID: &str = "abcDEF12_-3";

/// 가짜 Google이 받은 요청.
struct Seen {
    method: Method,
    url: String,
    /// 올린 파일이 그때 있었는지.
    file: Option<(PathBuf, bool)>,
}

/// 차례로 정해 둔 응답을 주는 Google.
#[derive(Default)]
struct FakeGoogle {
    answers: Mutex<VecDeque<Reply>>,
    seen: Mutex<Vec<Seen>>,
}

impl FakeGoogle {
    fn answer(&self, status: u16, headers: &[(&str, &str)], body: &str) {
        self.answers.lock().unwrap().push_back(Reply {
            status,
            headers: headers.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect(),
            body: body.as_bytes().to_vec(),
        });
    }

    fn urls(&self) -> Vec<String> {
        self.seen.lock().unwrap().iter().map(|s| s.url.clone()).collect()
    }
}

impl Http for FakeGoogle {
    fn send(&self, _: &Request, _: &AtomicBool) -> Result<Response, HttpError> {
        Err(HttpError::Failed("no AI in these tests".into()))
    }

    fn exchange(&self, request: &Exchange, progress: &dyn Fn(u64), _: &AtomicBool) -> Result<Reply, HttpError> {
        let file = match &request.payload {
            Payload::File { path, .. } => {
                let len = std::fs::metadata(path).map(|m| m.len());
                if let Ok(len) = len {
                    progress(len);
                }
                Some((path.clone(), len.is_ok()))
            }
            _ => None,
        };
        self.seen.lock().unwrap().push(Seen {
            method: request.method,
            url: request.url.clone(),
            file,
        });
        self.answers
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| HttpError::Failed("no answer left".into()))
    }
}

struct Editor {
    harness: Harness<'static, KatarinaApp>,
    google: Arc<FakeGoogle>,
    secrets: Arc<MemorySecrets>,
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

    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let started = Instant::now();
        while !done(self) {
            self.harness.step();
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "timed out waiting for {what}: {:?}",
                self.app().message()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        self.steps(2);
    }

    fn click(&mut self, label: &str) {
        self.harness.get_by_label(label).click();
        self.steps(3);
    }

    fn type_into(&mut self, label: &str, text: &str) {
        self.harness.get_by_role_and_label(Role::TextInput, label).click();
        self.steps(2);
        self.harness
            .get_by_role_and_label(Role::TextInput, label)
            .type_text(text);
        self.steps(2);
    }

    fn enabled(&self, label: &str) -> bool {
        !self.harness.get_by_label(label).accesskit_node().is_disabled()
    }

    fn shows(&self, label: &str) -> bool {
        self.harness.query_by_label(label).is_some()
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

    /// `KATARINA_UI_SCREENSHOTS`가 있으면 화면을 저장한다.
    fn screenshot(&mut self, name: &str) {
        if std::env::var_os("KATARINA_UI_SCREENSHOTS").is_some() {
            let shots = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-screenshots");
            std::fs::create_dir_all(&shots).unwrap();
            self.harness
                .render()
                .unwrap()
                .save(shots.join(format!("youtube-{name}.png")))
                .unwrap();
        }
    }

    fn secret(&self, which: Secret) -> Option<String> {
        self.secrets.get(which).unwrap()
    }

    /// 클라이언트 ID를 넣고 저장한다.
    fn save_client(&mut self) {
        assert!(!self.enabled("Google 계정으로 로그인"), "no client yet");
        self.type_into("클라이언트 ID", CLIENT_ID);
        self.click("클라이언트 저장");
        assert!(self.enabled("Google 계정으로 로그인"));
    }

    /// "Google 계정으로 로그인"을 누르고, 열린 주소의 돌아오는 주소로 브라우저처럼 코드를 보낸다.
    fn sign_in(&mut self) {
        self.harness.get_by_label("Google 계정으로 로그인").click();
        self.harness.step();
        let opened: Vec<String> = self
            .harness
            .output()
            .platform_output
            .commands
            .iter()
            .filter_map(|c| match c {
                OutputCommand::OpenUrl(open) => Some(open.url.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(opened.len(), 1, "the sign-in page opens once");
        let url = &opened[0];
        assert!(
            url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"),
            "{url}"
        );
        assert!(url.contains(&format!("client_id={CLIENT_ID}")));
        assert!(url.contains("code_challenge_method=S256"));
        let value = |name: &str| {
            let start = url.find(&format!("&{name}=")).unwrap() + name.len() + 2;
            url[start..].split('&').next().unwrap().to_string()
        };
        let redirect = value("redirect_uri");
        let port: u16 = redirect
            .strip_prefix("http%3A%2F%2F127.0.0.1%3A")
            .unwrap()
            .parse()
            .unwrap();
        self.steps(2);
        assert!(self.shows("브라우저에서 Google 계정으로 로그인하세요…"));

        self.google.answer(
            200,
            &[],
            r#"{"access_token":"access-test","expires_in":3599,"refresh_token":"refresh-test","token_type":"Bearer"}"#,
        );
        let mut browser = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let state = value("state");
        write!(
            browser,
            "GET /?state={state}&code=code-test&scope=x HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"
        )
        .unwrap();
        let mut page = String::new();
        browser.read_to_string(&mut page).unwrap();
        assert!(page.starts_with("HTTP/1.1 200"), "{page}");
        self.until("the sign-in", |e| e.secret(Secret::RefreshToken).is_some());
        assert_eq!(self.secret(Secret::RefreshToken).as_deref(), Some("refresh-test"));
        assert!(self.shows("Google 계정으로 로그인했습니다."));
        assert_eq!(
            self.google.urls().last().unwrap(),
            "https://oauth2.googleapis.com/token"
        );
    }

    /// 세션을 열고 파일을 한 번에 받는 YouTube.
    fn answer_upload(&self) {
        self.google.answer(
            200,
            &[(
                "Location",
                "https://www.googleapis.com/upload/youtube/v3/videos?uploadType=resumable&upload_id=test",
            )],
            "",
        );
        self.google
            .answer(201, &[], &format!(r#"{{"kind":"youtube#video","id":"{VIDEO_ID}"}}"#));
    }
}

fn editor(dir: &std::path::Path, clip: bool) -> Editor {
    editor_picking(dir, clip, None)
}

/// [`editor`]와 같고, 영상 파일 대화상자는 `video`를 고른다.
fn editor_picking(dir: &std::path::Path, clip: bool, video: Option<PathBuf>) -> Editor {
    let google = Arc::new(FakeGoogle::default());
    let secrets = Arc::new(MemorySecrets::default());
    let source = dir.join("원본.mp4");
    if clip {
        kit::make_clip(
            &kit::tools(),
            &source,
            &ClipSpec {
                frames: 30,
                ..ClipSpec::standard()
            },
        );
    }
    let mut import = clip.then_some(source);
    let mut video = video;
    let services = Services {
        pick_import: Box::new(move || import.take()),
        pick_video: Box::new(move || video.take()),
        export: ExportSettings {
            preset: "veryfast".into(),
            ..ExportSettings::default()
        },
        export_folder: Some(dir.to_path_buf()),
        http: google.clone(),
        youtube_secrets: secrets.clone(),
        ..common::services()
    };
    let mut harness = common::harness(services);
    harness.step();
    let mut e = Editor {
        harness,
        google,
        secrets,
    };
    if clip {
        e.harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
        let started = Instant::now();
        while e.app().project().duration() != 30 {
            e.harness.step();
            assert!(started.elapsed() < Duration::from_secs(60), "the clip to load");
        }
        e.steps(2);
    }
    e
}

#[test]
fn a_file_needs_a_sign_in_a_title_and_an_audience() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = editor(dir.path(), false);
    let file = dir.path().join("made.mp4");
    std::fs::write(&file, vec![7u8; 4096]).unwrap();
    e.harness
        .state_mut()
        .upload_file_to_youtube(file.clone(), Video::default());
    e.steps(3);
    assert!(e.app().is_youtube_dialog_open());
    common::check_names(&e.harness);
    assert!(e.shows("유튜브에 올리려면 Google 계정으로 로그인하세요."));
    assert!(e.shows("파일: made.mp4"));
    assert!(!e.enabled("올리기"), "signed out");

    e.save_client();
    assert_eq!(e.secret(Secret::ClientSecret), None);
    e.sign_in();
    assert!(!e.enabled("올리기"), "no title");
    assert!(e.shows("제목을 넣으세요."));
    e.type_into("제목", "첫 영상");
    assert!(!e.enabled("올리기"), "no audience");
    assert!(e.shows("아동용 영상인지 고르세요."));
    e.click("아니요, 아동용이 아닙니다");
    assert!(e.enabled("올리기"));

    e.answer_upload();
    e.click("올리기");
    e.until("the upload", |e| !e.app().is_uploading_to_youtube());
    let link = format!("https://youtu.be/{VIDEO_ID}");
    e.harness.get_by_label(&link);
    assert_eq!(e.app().message().unwrap().text, format!("유튜브에 올렸습니다: {link}"));
    let seen = e.google.seen.lock().unwrap();
    let put = seen.last().unwrap();
    assert_eq!(put.method, Method::Put);
    assert_eq!(put.file, Some((file.clone(), true)));
    drop(seen);
    // 이미 있던 파일은 지우지 않는다.
    assert!(file.exists());
}

#[test]
fn a_video_file_picked_from_the_menu_is_uploaded_under_a_plain_name() {
    let dir = tempfile::tempdir().unwrap();
    // curl에 그대로 넘기지 못하는 이름("-"는 표준 입력을 뜻한다. Windows에서는 한글 이름도 그렇다).
    let file = dir.path().join("-");
    std::fs::write(&file, vec![7u8; 4096]).unwrap();
    let mut e = editor_picking(dir.path(), false, Some(file.clone()));
    e.menu(&["파일", "내보내기", "유튜브", "외부 영상 파일 내보내기…"]);
    assert!(e.app().is_youtube_dialog_open());
    assert!(e.shows("파일: -"));
    // 제목은 파일 이름으로 채운다.
    assert_eq!(
        e.harness
            .get_by_role_and_label(Role::TextInput, "제목")
            .value()
            .as_deref(),
        Some("-")
    );
    e.save_client();
    e.sign_in();
    e.click("아니요, 아동용이 아닙니다");
    e.answer_upload();
    e.click("올리기");
    e.until("the upload", |e| !e.app().is_uploading_to_youtube());
    e.harness.get_by_label(&format!("https://youtu.be/{VIDEO_ID}"));
    // 임시 폴더에 건 "upload"를 올렸고, 끝나면 그 폴더는 지우고 원래 파일은 둔다.
    let seen = e.google.seen.lock().unwrap();
    let (sent, existed) = seen.last().unwrap().file.clone().unwrap();
    drop(seen);
    assert!(existed);
    assert_eq!(sent.file_name().unwrap(), "upload");
    assert_ne!(sent.parent(), file.parent());
    assert!(!sent.exists());
    assert!(file.exists());
}

#[test]
fn the_sequence_is_exported_uploaded_and_cleaned_up() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = editor(dir.path(), true);
    e.menu(&["파일", "내보내기", "유튜브", "현재 작업 영상 내보내기…"]);
    assert!(e.app().is_youtube_dialog_open());
    // 제목은 시퀀스 이름으로 채운다. 시퀀스가 1920×1080이 아니면 소스와 일치로 내보낸다.
    assert_eq!(
        e.harness
            .get_by_role_and_label(Role::TextInput, "제목")
            .value()
            .as_deref(),
        Some("시퀀스 01")
    );
    e.save_client();
    e.sign_in();
    e.click("아니요, 아동용이 아닙니다");
    e.answer_upload();
    e.click("올리기");
    e.until("the export and the upload", |e| !e.app().is_uploading_to_youtube());
    e.harness.get_by_label(&format!("https://youtu.be/{VIDEO_ID}"));
    e.screenshot("uploaded");

    // 내보낸 파일은 올리는 동안 있었고, 끝나면 임시 폴더째 지운다.
    let seen = e.google.seen.lock().unwrap();
    let (uploaded, there) = seen.last().unwrap().file.clone().unwrap();
    drop(seen);
    assert!(there, "the exported file was there while it was sent");
    assert_eq!(uploaded.file_name().unwrap(), "upload.mp4");
    assert!(!uploaded.exists() && !uploaded.parent().unwrap().exists());
    // 내보내기 폴더에는 아무것도 쓰지 않는다.
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        1,
        "only the source clip"
    );

    // 로그아웃하면 키체인에서 지우고 Google에 취소를 알린다.
    e.google.answer(200, &[], "");
    e.click("로그아웃");
    assert_eq!(e.secret(Secret::RefreshToken), None);
    assert!(e.enabled("Google 계정으로 로그인"));
    e.until("the revoke", |e| {
        e.google
            .urls()
            .last()
            .is_some_and(|u| u == "https://oauth2.googleapis.com/revoke")
    });
    assert!(!e.enabled("올리기"));
    e.click("닫기");
    assert!(!e.app().is_youtube_dialog_open());
}
