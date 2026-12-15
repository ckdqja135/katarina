//! 내보내기 화면에서 형식과 사전 설정을 골라 실제로 내보낸다: ProRes(자막은 WebVTT 파일로 따로), 알파를 담은
//! ProRes 4444, PNG 시퀀스, 파형 오디오.

mod common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::{KatarinaApp, MessageKind, Services};
use katarina_export::ExportSettings;
use katarina_media::probe;
use katarina_testkit::{self as kit, ClipSpec};

struct Editor {
    harness: Harness<'static, KatarinaApp>,
    dir: tempfile::TempDir,
}

impl Editor {
    /// 1초 영상을 가져온 편집 화면.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("원본.mp4");
        kit::make_clip(
            &kit::tools(),
            &source,
            &ClipSpec {
                frames: 30,
                ..ClipSpec::standard()
            },
        );
        let imports: Rc<RefCell<VecDeque<PathBuf>>> = Rc::new(RefCell::new(VecDeque::from([source])));
        let services = Services {
            pick_import: Box::new(move || imports.borrow_mut().pop_front()),
            export: ExportSettings {
                preset: "veryfast".into(),
                ..ExportSettings::default()
            },
            export_folder: Some(dir.path().to_path_buf()),
            ..common::services()
        };
        let mut harness = common::harness(services);
        harness.step();
        harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
        let mut editor = Self { harness, dir };
        editor.until("the clip to load", |app| app.project().duration() == 30);
        editor.steps(2);
        editor
    }

    fn app(&self) -> &KatarinaApp {
        self.harness.state()
    }

    fn steps(&mut self, n: usize) {
        for _ in 0..n {
            self.harness.step();
        }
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
    }

    /// 목록 `combo`를 열어 `item`을 고른다.
    fn choose(&mut self, combo: &str, item: &str) {
        self.harness.get_by_role_and_label(Role::ComboBox, combo).click();
        self.steps(2);
        let node = self.harness.get_by_label(item);
        assert!(!node.accesskit_node().is_disabled(), "{item} cannot be chosen");
        // 목록이 길어 보이는 곳 밖에 있을 수 있으므로 화면 읽기 프로그램처럼 누르고 목록을 닫는다.
        node.click_accesskit();
        self.steps(2);
        eframe::egui::Popup::close_all(&self.harness.ctx);
        self.steps(2);
    }

    /// 내보내기 단추를 누르고 끝날 때까지 기다린다. 성공 알림이어야 한다.
    fn export(&mut self, what: &str) {
        self.harness.get_by_role_and_label(Role::Button, "내보내기").click();
        self.steps(2);
        self.until(what, |app| !app.is_exporting() && app.message().is_some());
        let message = self.app().message().unwrap();
        assert_eq!(message.kind, MessageKind::Success, "{what}: {message:?}");
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
}

#[test]
fn formats_and_presets_are_chosen_on_the_export_page() {
    let mut e = Editor::new();
    // 0초에 3초짜리 자막 하나(따로 쓴 WebVTT 파일로 확인한다).
    e.harness
        .key_press_modifiers(Modifiers::COMMAND | Modifiers::ALT, Key::C);
    e.steps(2);
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::M);
    e.steps(2);

    // Apple ProRes: 비디오에 ProRes 프로필, 오디오는 비압축(PCM). 자막은 WebVTT 파일로 따로.
    e.choose("형식", "Apple ProRes");
    e.choose("내보내기 옵션", "영상 + 자막 파일 따로");
    e.choose("파일 형식", "WebVTT(.vtt)");
    e.harness.get_by_role_and_label(Role::Button, "메타데이터").click();
    e.steps(2);
    common::check_names(&e.harness);
    e.export("the ProRes export");
    let movie = probe(&kit::tools(), &e.file("시퀀스 01.mov")).unwrap();
    assert_eq!(movie.video.as_ref().unwrap().codec, "prores");
    assert_eq!(movie.audio.as_ref().unwrap().codec, "pcm_s16le");
    // 3초 자막이 시퀀스를 90프레임으로 늘렸다(1초 뒤는 클립이 없다).
    let vtt = std::fs::read_to_string(e.file("시퀀스 01.vtt")).unwrap();
    assert_eq!(vtt, "WEBVTT\n\n1\n00:00:00.000 --> 00:00:03.000\n새 자막\n\n");
    std::fs::remove_file(e.file("시퀀스 01.mov")).unwrap();
    e.choose("내보내기 옵션", "없음");

    // 사전 설정 "Apple ProRes 4444(알파 포함)": 클립이 없는 곳은 투명하다.
    e.choose("사전 설정", "Apple ProRes 4444(알파 포함)");
    e.harness.get_by_label("알파 채널 포함");
    e.export("the ProRes 4444 export");
    let alpha = kit::run(
        std::process::Command::new(&kit::tools().ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-i"])
            .arg(e.file("시퀀스 01.mov"))
            .args(["-vf", "alphaextract", "-pix_fmt", "gray", "-f", "rawvideo", "pipe:1"]),
    );
    let alpha: Vec<u8> = alpha.as_chunks::<{ 320 * 180 }>().0.iter().map(|f| f[160]).collect();
    assert_eq!(alpha.len(), 90);
    assert!(alpha[10] > 247 && alpha[60] < 8, "{alpha:?}");

    // 형식 PNG: 번호 붙인 그림, 소리 없음.
    e.choose("형식", "PNG");
    common::check_names(&e.harness);
    e.export("the PNG sequence");
    for n in [0, 89] {
        assert!(e.file(&format!("시퀀스 01{n:03}.png")).is_file(), "still {n}");
    }
    assert!(!e.file("시퀀스 01090.png").exists());
    assert!(
        e.app().message().unwrap().text.contains("시퀀스 01000.png"),
        "{:?}",
        e.app().message()
    );

    // 파형 오디오: 소리만, 비디오 묶음 없음.
    e.choose("형식", "파형 오디오");
    assert!(e.harness.query_by_role_and_label(Role::Button, "비디오").is_none());
    common::check_names(&e.harness);
    e.export("the WAV export");
    let sound = probe(&kit::tools(), &e.file("시퀀스 01.wav")).unwrap();
    assert!(sound.video.is_none());
    assert_eq!(sound.audio.as_ref().unwrap().codec, "pcm_s16le");

    // MP3: 비트 전송률을 고른다. 5.1은 담지 못해 고를 수 없다.
    e.choose("형식", "MP3");
    e.choose("오디오 비트 전송률", "192 kbps");
    e.harness.get_by_role_and_label(Role::ComboBox, "채널").click();
    e.steps(2);
    assert!(e.harness.get_by_label("5.1").accesskit_node().is_disabled());
    eframe::egui::Popup::close_all(&e.harness.ctx);
    e.steps(2);
    common::check_names(&e.harness);
    e.export("the MP3 export");
    let mp3 = e.file("시퀀스 01.mp3");
    let sound = probe(&kit::tools(), &mp3).unwrap();
    assert!(sound.video.is_none());
    assert_eq!(sound.audio.as_ref().unwrap().codec, "mp3");
    // 3초에 192 kbps면 72,000바이트쯤이다(320 kbps면 120,000바이트).
    let size = std::fs::metadata(&mp3).unwrap().len();
    assert!((70_000..80_000).contains(&size), "{size}");
}

#[test]
fn h264_can_use_the_hardware_encoder() {
    let hardware = "가능하면 하드웨어 인코더 사용";
    let mut e = Editor::new();
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::M);
    // 하드웨어 인코딩 칸은 FFmpeg의 인코더 목록을 읽은 뒤에 나온다(하드웨어 인코더는 macOS에만 있다).
    let started = Instant::now();
    while e.harness.query_by_label(hardware).is_none() && started.elapsed() < Duration::from_secs(10) {
        e.steps(1);
        std::thread::sleep(Duration::from_millis(5));
    }
    if !cfg!(target_os = "macos") {
        assert!(e.harness.query_by_label(hardware).is_none());
        return;
    }
    e.harness.get_by_label(hardware).click_accesskit();
    e.steps(2);
    // 2패스는 하드웨어 인코더가 받지 않아 그 까닭을 보인다.
    let declined = "하드웨어 인코더는 2패스로 인코딩하지 않습니다. 이 설정은 소프트웨어 인코더로 내보냅니다.";
    e.choose("비트 전송률 인코딩", "VBR, 2패스");
    e.harness.get_by_label(declined);
    e.choose("비트 전송률 인코딩", "VBR, 1패스");
    assert!(e.harness.query_by_label(declined).is_none());
    common::check_names(&e.harness);
    e.export("the hardware H.264 export");
    let movie = probe(&kit::tools(), &e.file("시퀀스 01.mp4")).unwrap();
    assert_eq!(movie.video.as_ref().unwrap().codec, "h264");
    assert_eq!(movie.frame_count, 30);
}
