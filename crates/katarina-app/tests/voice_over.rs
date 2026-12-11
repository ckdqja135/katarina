//! 보이스오버 녹음을 실제 앱으로(가짜 마이크): 트랙 헤더의 마이크와 설정 창, 프리롤, 펀치 인/아웃, 테이크 삭제,
//! 입력 오류와 입력 장치가 없을 때.

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{Event, Key, Modifiers, PointerButton, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use katarina_app::{KatarinaApp, Services};
use katarina_core::{AssetId, SeqFrame};
use katarina_media::{AudioInput, InputFormat};
use katarina_testkit::{self as kit, ClipSpec};

/// 오디오 트랙 믹서 아래 줄의 녹음 단추.
const RECORD: &str = "녹음(녹음 활성 트랙에 내레이션)";

/// 가짜 마이크의 상태. 테스트가 소리를 넣고, 앱이 꺼내 간다.
#[derive(Default)]
struct MicState {
    /// 연 장치와 앱이 바란 샘플 레이트.
    opened: Option<(String, u32)>,
    running: bool,
    /// 아직 앱이 꺼내 가지 않은 소리(채널별).
    pending: Vec<Vec<f32>>,
    discards: usize,
    error: Option<String>,
}

/// 48kHz 마이크: 기본 입력은 2채널, "USB 오디오"는 4채널.
struct Mic(Arc<Mutex<MicState>>);

impl Mic {
    fn channels_of(device: &str) -> u16 {
        match device {
            "" => 2,
            "USB 오디오" => 4,
            _ => 0,
        }
    }
}

impl AudioInput for Mic {
    fn devices(&self) -> Vec<String> {
        vec!["USB 오디오".into()]
    }
    fn channels(&self, device: &str) -> u16 {
        Self::channels_of(device)
    }
    fn start(&mut self, device: &str, sample_rate: u32) -> Result<InputFormat, String> {
        let channels = Self::channels_of(device);
        if channels == 0 {
            return Err(format!("no input device named {device}"));
        }
        let mut s = self.0.lock().unwrap();
        *s = MicState {
            opened: Some((device.to_string(), sample_rate)),
            running: true,
            pending: vec![Vec::new(); usize::from(channels)],
            discards: s.discards,
            error: None,
        };
        Ok(InputFormat {
            sample_rate: 48_000,
            channels,
        })
    }
    fn read(&mut self) -> Vec<Vec<f32>> {
        let mut s = self.0.lock().unwrap();
        s.pending.iter_mut().map(std::mem::take).collect()
    }
    fn discard(&mut self) {
        let mut s = self.0.lock().unwrap();
        s.pending.iter_mut().for_each(Vec::clear);
        s.discards += 1;
    }
    fn error(&self) -> Option<String> {
        self.0.lock().unwrap().error.clone()
    }
    fn stop(&mut self) {
        self.0.lock().unwrap().running = false;
    }
}

/// 채널 `c`의 `k`번째 샘플(채널마다 다르고, 실수 WAV로 그대로 남는 값).
fn sample(c: usize, k: usize) -> f32 {
    (k % 10_000) as f32 / 40_000.0 + c as f32 * 0.25
}

struct Studio {
    harness: Harness<'static, KatarinaApp>,
    mic: Arc<Mutex<MicState>>,
    /// 마이크에 넣은 샘플 수.
    fed: usize,
    dir: tempfile::TempDir,
}

/// 12초 영상(30fps, 48kHz)을 V1·A1에 놓은 편집 화면. `prefs`가 있으면 그 설정 파일로 시작한다.
fn studio(prefs: Option<&str>) -> Studio {
    studio_with(prefs, true)
}

fn studio_with(prefs: Option<&str>, microphone: bool) -> Studio {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("원본.mp4");
    kit::make_clip(&kit::tools(), &source, &ClipSpec::standard());
    let settings = dir.path().join("설정").join("preferences.json");
    if let Some(json) = prefs {
        std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
        std::fs::write(&settings, json).unwrap();
    }
    let mic = Arc::new(Mutex::new(MicState::default()));
    let mut queue = Some(source);
    let mut services = Services {
        pick_import: Box::new(move || queue.take()),
        preferences: Some(settings),
        ..common::services()
    };
    if microphone {
        services.audio_input = Box::new(Mic(mic.clone()));
    }
    let mut harness = common::harness(services);
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
    let mut s = Studio {
        harness,
        mic,
        fed: 0,
        dir,
    };
    s.wait("the clip to load", |app| app.project().duration() == 360);
    s.steps(2);
    s
}

impl Studio {
    fn app(&self) -> &KatarinaApp {
        self.harness.state()
    }

    fn steps(&mut self, n: usize) {
        for _ in 0..n {
            self.harness.step();
        }
    }

    #[track_caller]
    fn wait(&mut self, what: &str, done: impl Fn(&KatarinaApp) -> bool) {
        let started = Instant::now();
        while !done(self.app()) {
            self.harness.step();
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "timed out waiting for {what}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn press(&mut self, role: Role, label: &str) {
        self.harness.get_by_role_and_label(role, label).click();
        self.steps(3);
    }

    fn click(&mut self, p: eframe::egui::Pos2) {
        self.harness.hover_at(p);
        self.steps(1);
        self.harness.drag_at(p);
        self.steps(1);
        self.harness.drop_at(p);
        self.steps(2);
    }

    fn seek(&mut self, frame: i64) {
        let p = self.app().timeline().ruler_point(frame).unwrap();
        self.click(p);
        assert_eq!(self.app().project().playhead(), SeqFrame(frame));
    }

    fn mic_button(&mut self, track: &str) {
        self.press(Role::Button, &format!("{track} 보이스오버 녹음"));
    }

    /// 마이크를 오른쪽 클릭해 설정 창을 연다.
    fn open_settings(&mut self, track: &str) {
        let p = self
            .harness
            .get_by_role_and_label(Role::Button, &format!("{track} 보이스오버 녹음"))
            .rect()
            .center();
        let button = |pressed| Event::PointerButton {
            pos: p,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.harness.hover_at(p);
        self.steps(1);
        self.harness.event(button(true));
        self.steps(1);
        self.harness.event(button(false));
        self.steps(3);
        self.press(Role::Button, "보이스오버 녹음 설정…");
        assert!(self.harness.query_by_label("보이스오버 녹음 설정").is_some());
    }

    /// 마이크에 `n` 샘플을 넣는다(모든 채널).
    fn feed(&mut self, n: usize) {
        let mut s = self.mic.lock().unwrap();
        for (c, channel) in s.pending.iter_mut().enumerate() {
            channel.extend((self.fed..self.fed + n).map(|k| sample(c, k)));
        }
        self.fed += n;
    }

    fn discards(&self) -> usize {
        self.mic.lock().unwrap().discards
    }

    fn message(&self) -> String {
        self.app().message().map(|m| m.text.clone()).unwrap_or_default()
    }

    fn assets(&self) -> usize {
        self.app().project().assets().len()
    }

    /// 녹음한 항목(두 번째 항목)과 그 파일.
    fn take(&self) -> (AssetId, PathBuf) {
        let asset = &self.app().project().assets()[1];
        (asset.id, asset.info.path.clone())
    }

    /// `track`에서 `asset`을 쓰는 클립의 (시작, 끝).
    fn placed(&self, track: &str, asset: AssetId) -> Vec<(i64, i64)> {
        let seq = self.app().project().sequence().unwrap();
        seq.tracks()
            .find(|t| t.name == track)
            .unwrap()
            .clips()
            .iter()
            .filter(|c| c.asset == asset)
            .map(|c| (c.start.0, c.end().0))
            .collect()
    }

    fn folder(&self) -> PathBuf {
        self.dir.path().join("설정").join("Voice-over Recordings")
    }

    fn files(&self) -> Vec<String> {
        std::fs::read_dir(self.folder())
            .map(|d| {
                d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// 모노 32비트 실수 48kHz WAV의 샘플.
fn wav(path: &Path) -> Vec<f32> {
    let bytes = std::fs::read(path).unwrap();
    assert_eq!(&bytes[..4], b"RIFF");
    let word = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
    let long = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    // 실수, 모노, 48kHz, 32비트.
    assert_eq!((word(20), word(22), long(24), word(34)), (3, 1, 48_000, 32));
    assert_eq!(&bytes[36..40], b"data");
    assert_eq!(long(40) as usize, bytes.len() - 44);
    bytes[44..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}

#[test]
fn settings_are_kept_and_a_take_at_the_end_lands_on_its_track_as_one_undoable_step() {
    let mut s = studio(None);
    // 취소하면 바뀐 것이 남지 않는다.
    s.open_settings("A1");
    common::check_names(&s.harness);
    s.press(Role::Button, "취소");
    assert!(s.harness.query_by_label("보이스오버 녹음 설정").is_none());

    // 이름·소스·입력 채널·프리롤을 바꿔 확인하면 설정 파일에 남는다.
    s.open_settings("A1");
    let name = s.harness.get_by_role_and_label(Role::TextInput, "이름");
    name.click();
    s.steps(1);
    s.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    s.harness
        .get_by_role_and_label(Role::TextInput, "이름")
        .type_text("내레이션");
    s.steps(2);
    s.press(Role::ComboBox, "소스");
    s.press(Role::Button, "USB 오디오");
    s.press(Role::ComboBox, "입력");
    s.press(Role::Button, "채널 4");
    s.harness.get_by_role_and_label(Role::SpinButton, "프리롤").click();
    s.steps(2);
    s.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    s.harness
        .get_by_role_and_label(Role::SpinButton, "프리롤")
        .type_text("0");
    s.harness.key_press(Key::Tab);
    s.steps(2);
    s.press(Role::Button, "확인");
    assert!(s.harness.query_by_label("보이스오버 녹음 설정").is_none());
    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(s.dir.path().join("설정").join("preferences.json")).unwrap()).unwrap();
    let vo = &saved["voice_over"];
    assert_eq!(
        (vo["name"].as_str(), vo["source"].as_str(), vo["input_channel"].as_u64()),
        (Some("내레이션"), Some("USB 오디오"), Some(3))
    );
    assert_eq!(
        (vo["preroll_ms"].as_u64(), vo["postroll_ms"].as_u64()),
        (Some(0), Some(2000))
    );

    // 오디오 트랙 믹서에서 A3을 녹음 활성화하고 아래 줄의 녹음 단추를 누르면, 시퀀스 끝(재생할 수 없는 자리)에서
    // A3에 녹음한다: 재생하지 않고 바로 센다.
    s.harness.key_press(Key::End);
    s.harness.key_press_modifiers(Modifiers::SHIFT, Key::Num6);
    s.steps(3);
    s.press(Role::Button, "A3 녹음 활성화");
    s.press(Role::Button, RECORD);
    let a3 = s
        .app()
        .project()
        .sequence()
        .unwrap()
        .tracks()
        .find(|t| t.name == "A3")
        .unwrap()
        .id;
    assert_eq!(s.app().voice_over_track(), Some(a3));
    assert_eq!(s.mic.lock().unwrap().opened, Some(("USB 오디오".to_string(), 48_000)));
    assert!(s.harness.query_by_label("● 녹음 중").is_some());
    s.feed(4800);
    s.steps(2);
    s.feed(800);
    s.press(Role::Button, RECORD);
    assert_eq!(s.app().voice_over_track(), None);
    assert!(!s.mic.lock().unwrap().running);
    s.wait("the take to be placed", |app| app.project().assets().len() == 2);

    // 파일은 앱 데이터 폴더의 "Voice-over Recordings/내레이션 1.wav"이고, 고른 채널(4)의 소리가 모두 들어 있다.
    let (asset, path) = s.take();
    assert_eq!(path, s.folder().join("내레이션 1.wav"));
    let expected: Vec<f32> = (0..5600).map(|k| sample(3, k)).collect();
    assert_eq!(wav(&path), expected);
    // 0.1166…초는 3프레임(30fps): A3의 360에 놓이고, A1은 그대로다.
    assert_eq!(s.placed("A3", asset), [(360, 363)]);
    assert!(s.placed("A1", asset).is_empty());
    assert!(s.message().starts_with("보이스오버 녹음됨: "), "{}", s.message());
    let labels: Vec<_> = s
        .app()
        .project()
        .history()
        .iter()
        .filter(|h| h.applied)
        .map(|h| h.label)
        .collect();
    assert_eq!(labels.last(), Some(&"보이스오버 녹음"));

    // 되돌리면 클립과 항목이 함께 사라진다(파일은 남는다).
    s.harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    s.steps(2);
    assert_eq!(s.assets(), 1);
    assert!(s.placed("A3", asset).is_empty());
    assert!(path.exists());

    // 소리를 받기 전에 멈추면 아무것도 놓지 않는다.
    s.press(Role::Button, RECORD);
    s.press(Role::Button, RECORD);
    assert_eq!(s.message(), "보이스오버 녹음 중지됨(녹음 내용 없음)");
    s.steps(3);
    assert_eq!(s.assets(), 1);
    assert_eq!(s.files(), ["내레이션 1.wav"]);
}

#[test]
fn the_preroll_plays_into_the_playhead_and_only_what_follows_is_kept() {
    // 기본 설정: 프리롤 2초, 입력 채널 1.
    let mut s = studio(None);
    s.seek(100);
    s.mic_button("A1");
    assert!(s.app().voice_over_track().is_some());
    // 재생 시계가 돌기 시작하면(프리롤의 처음, 40프레임 근처) 그때부터 받은 소리를 센다.
    s.wait("playback to start", |app| {
        app.player_snapshot().is_some_and(|p| p.started)
    });
    s.steps(1);
    assert_eq!(s.discards(), 1);
    // 녹음 시작점까지 남은 초를 센다.
    assert!(s.harness.query_by_label("2").is_some());
    s.feed(96_000 + 4800);
    s.steps(2);
    // 재생/정지(Space)로 끝낸다.
    s.harness.key_press(Key::Space);
    s.steps(1);
    assert_eq!(s.app().voice_over_track(), None);
    assert!(!s.app().player_snapshot().unwrap().playing);
    s.wait("the take to be placed", |app| app.project().assets().len() == 2);

    // 파일은 재생 헤드(100) 뒤의 소리만 담고, 그만큼 A1의 100부터 덮어쓴다. 앞의 프리롤(첫 샘플 자리부터
    // 100까지, 60프레임. 재생 시계를 늦게 읽으면 그보다 짧다)은 버린다.
    let (asset, path) = s.take();
    assert_eq!(path.file_name().unwrap(), "보이스오버 1.wav");
    let kept = wav(&path);
    let skipped = s.fed - kept.len();
    assert!(
        (48_000..=96_000).contains(&skipped) && skipped.is_multiple_of(1600),
        "skipped {skipped}"
    );
    let expected: Vec<f32> = (skipped..s.fed).map(|k| sample(0, k)).collect();
    assert_eq!(kept, expected);
    let frames = (kept.len() / 1600) as i64;
    assert_eq!(s.placed("A1", asset), [(100, 100 + frames)]);
}

#[test]
fn punch_in_and_out_records_the_marked_range_and_stops_by_itself() {
    let mut s = studio(Some(r#"{"voice_over": {"preroll_ms": 0, "postroll_ms": 300}}"#));
    s.seek(200);
    s.harness.key_press(Key::I);
    s.seek(229);
    s.harness.key_press(Key::O);
    s.steps(2);
    s.seek(50);
    s.mic_button("A1");
    // 시작 표시에서 재생한다(재생 헤드는 쓰지 않는다).
    s.wait("playback to start", |app| {
        app.player_snapshot().is_some_and(|p| p.started)
    });
    s.steps(1);
    s.feed(48_000 + 9600);
    // 끝 표시 다음(230) + 포스트롤 0.3초가 지나면 저절로 멈춘다.
    s.wait("the take to stop", |app| app.voice_over_track().is_none());
    s.wait("the take to be placed", |app| app.project().assets().len() == 2);
    assert!(!s.app().player_snapshot().unwrap().playing);
    let (asset, path) = s.take();
    let expected: Vec<f32> = (0..48_000).map(|k| sample(0, k)).collect();
    assert_eq!(wav(&path), expected);
    assert_eq!(s.placed("A1", asset), [(200, 230)]);
}

#[test]
fn deleting_the_take_or_losing_the_input_leaves_nothing_behind() {
    let mut s = studio(Some(r#"{"voice_over": {"preroll_ms": 0}}"#));
    s.harness.key_press(Key::End);
    s.steps(2);

    // 녹음 중에 설정 창의 테이크 삭제.
    s.mic_button("A1");
    s.feed(9600);
    s.steps(2);
    s.open_settings("A1");
    s.press(Role::Button, "테이크 삭제");
    assert!(s.harness.query_by_label("보이스오버 녹음 설정").is_none());
    assert_eq!(s.message(), "보이스오버 테이크 삭제됨");
    assert_eq!(s.app().voice_over_track(), None);
    assert!(!s.mic.lock().unwrap().running);

    // 녹음 중에 입력 장치가 멈추면 테이크를 버리고 알린다.
    s.mic_button("A1");
    s.feed(9600);
    s.steps(2);
    s.mic.lock().unwrap().error = Some("device unplugged".into());
    s.steps(2);
    assert_eq!(s.app().voice_over_track(), None);
    assert!(
        s.message()
            .starts_with("오디오 입력이 멈춰 보이스오버 녹음을 버렸습니다(device unplugged)")
    );
    assert!(!s.mic.lock().unwrap().running);

    s.steps(3);
    assert_eq!(s.assets(), 1);
    assert!(s.files().is_empty());
}

/// 소스가 "기본 입력"이면 설정 ▸ 오디오 하드웨어의 기본 입력으로 녹음한다.
#[test]
fn the_default_source_records_from_the_audio_hardware_default_input() {
    let mut s = studio(Some(
        r#"{"voice_over": {"preroll_ms": 0}, "audio_hardware": {"default_input": "USB 오디오"}}"#,
    ));
    s.harness.key_press(Key::End);
    s.steps(2);
    s.mic_button("A1");
    assert_eq!(s.mic.lock().unwrap().opened, Some(("USB 오디오".to_string(), 48_000)));
    s.mic_button("A1");
    assert_eq!(s.app().voice_over_track(), None);
}

#[test]
fn without_a_microphone_recording_says_so() {
    let mut s = studio_with(None, false);
    s.mic_button("A1");
    assert_eq!(s.app().voice_over_track(), None);
    assert_eq!(
        s.message(),
        "녹음할 입력 장치(마이크)가 없습니다. 마이크를 연결한 뒤 다시 녹음하세요."
    );
}
