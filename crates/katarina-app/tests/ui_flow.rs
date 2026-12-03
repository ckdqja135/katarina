//! 실제 앱 코드를 화면 없이 구동해 1A의 전체 흐름을 검증한다.
//!
//! 가져오기 → 재생 → 반복 스크러빙 → 두 지점 분할 → 가운데 삭제 → 컷을 넘겨
//! 미리보기 → MP4 내보내기 → 결과 판독.
//!
//! 창, 운영체제 파일 대화상자, 실제 오디오 장치만 대체한다(각각 테스트
//! 하네스, 정해 둔 경로, 가상 장치). 버튼·단축키·타임라인 입력과 그 뒤의
//! 편집·재생·내보내기는 앱이 실제로 쓰는 코드다.
//!
//! `KATARINA_UI_SCREENSHOTS` 환경 변수가 있으면 단계마다 화면을
//! `target/tmp/ui-screenshots/`에 저장한다. 없으면 파일을 남기지 않는다.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use eframe::egui::{self, Key};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use katarina_app::{KatarinaApp, MessageKind, Services};
use katarina_export::ExportSettings;
use katarina_media::{AudioBackend, SimulatedAudio};
use katarina_testkit::{self as kit, ClipSpec};

const TIMEOUT: Duration = Duration::from_secs(30);

struct Flow {
    harness: Harness<'static, KatarinaApp>,
    /// 화면을 저장할 폴더. 저장하지 않으면 `None`.
    shots: Option<PathBuf>,
    shot: u32,
}

impl Flow {
    fn app(&self) -> &KatarinaApp {
        self.harness.state()
    }

    fn steps(&mut self, n: usize) {
        for _ in 0..n {
            self.harness.step();
        }
    }

    /// 조건이 맞을 때까지 화면을 계속 그린다(실제 시간으로 기다린다).
    fn until(&mut self, what: &str, done: impl Fn(&KatarinaApp) -> bool) {
        let started = Instant::now();
        loop {
            self.harness.step();
            if done(self.app()) {
                return;
            }
            if started.elapsed() > TIMEOUT {
                self.screenshot("timeout");
                panic!("timed out waiting for {what}; message: {:?}", self.app().message());
            }
            sleep(Duration::from_millis(4));
        }
    }

    fn screenshot(&mut self, name: &str) {
        let Some(shots) = &self.shots else { return };
        self.shot += 1;
        let path = shots.join(format!("{:02}-{name}.png", self.shot));
        self.harness
            .render()
            .expect("render")
            .save(&path)
            .expect("save screenshot");
    }

    fn click(&mut self, label: &str) {
        self.harness.get_by_label(label).click();
        self.steps(3);
    }

    fn press(&mut self, key: Key) {
        self.harness.key_press(key);
        self.steps(2);
    }

    /// 타임라인의 한 지점을 클릭한다.
    fn click_at(&mut self, point: egui::Pos2) {
        self.harness.hover_at(point);
        self.steps(1);
        self.harness.drag_at(point);
        self.steps(1);
        self.harness.drop_at(point);
        self.steps(2);
    }

    fn ruler(&self, frame: i64) -> egui::Pos2 {
        self.app().timeline().ruler_point(frame).expect("timeline was drawn")
    }

    fn track(&self, frame: i64) -> egui::Pos2 {
        self.app().timeline().track_point(frame).expect("timeline was drawn")
    }

    fn position(&self) -> i64 {
        self.app().project().playhead().0
    }

    fn clip_count(&self) -> usize {
        self.app().project().sequence().map_or(0, |s| s.clips().len())
    }

    /// 화면에 표시 중인 프레임의 (시퀀스 위치, 그려진 소스 프레임 번호).
    fn shown(&self) -> Option<(i64, u32)> {
        shown(self.app())
    }

    /// 화면이 시퀀스 위치 `seq`의 프레임을 보여 줄 때까지 기다리고 소스 프레임 번호를 돌려준다.
    fn wait_for_frame(&mut self, seq: i64) -> u32 {
        self.until(&format!("frame {seq} on screen"), |app| {
            shown(app).is_some_and(|(at, _)| at == seq)
        });
        self.shown().unwrap().1
    }
}

fn shown(app: &KatarinaApp) -> Option<(i64, u32)> {
    let frame = app.player_snapshot()?.frame.as_ref()?;
    Some((
        frame.seq_frame.0,
        kit::frame_number(&frame.rgba, frame.width, frame.height, 4),
    ))
}

fn playing(app: &KatarinaApp) -> bool {
    app.player_snapshot().is_some_and(|s| s.playing)
}

#[test]
fn import_edit_preview_export() {
    let dir = tempfile::tempdir().unwrap();
    let tools = kit::tools();
    let source = dir.path().join("여행 영상 원본.mp4");
    kit::make_clip(&tools, &source, &ClipSpec::standard());
    let junk = dir.path().join("영상 아님.mp4");
    std::fs::write(&junk, b"not a video").unwrap();
    let output = dir.path().join("결과 영상.mp4");
    let source_bytes = std::fs::read(&source).unwrap();

    // 대화상자 대신: 가져오기는 정해 둔 순서대로, 내보내기는 정해 둔 경로로.
    let imports: Rc<RefCell<VecDeque<PathBuf>>> = Rc::new(RefCell::new(VecDeque::new()));
    let suggested: Rc<RefCell<Option<(PathBuf, String)>>> = Rc::default();
    let captured: Arc<Mutex<Vec<Vec<f32>>>> = Arc::default();
    let services = Services {
        pick_import: Box::new({
            let imports = imports.clone();
            move || imports.borrow_mut().pop_front()
        }),
        pick_export: Box::new({
            let (suggested, output) = (suggested.clone(), output.clone());
            move |folder: &Path, name: &str| {
                *suggested.borrow_mut() = Some((folder.to_path_buf(), name.to_string()));
                Some(output.clone())
            }
        }),
        audio: AudioBackend::Simulated(SimulatedAudio {
            sample_rate: 48_000,
            captured: captured.clone(),
        }),
        export: ExportSettings::default(),
        check_update: |_| None,
    };

    let shots = std::env::var_os("KATARINA_UI_SCREENSHOTS").map(|_| {
        let shots = Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-screenshots");
        let _ = std::fs::remove_dir_all(&shots);
        std::fs::create_dir_all(&shots).unwrap();
        shots
    });
    let harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 820.0))
        // 실제 앱에서는 eframe이 시스템 글꼴(한글)을 붙여 준다. 하네스에서는 직접 붙인다.
        .with_context_setup(|ctx| ctx.add_font_provider(Arc::new(egui_system_font_provider::SystemFontProvider::new())))
        .wgpu()
        .build_eframe(|cc| KatarinaApp::new(cc, services));
    let mut flow = Flow {
        harness,
        shots,
        shot: 0,
    };

    // ── 빈 프로젝트 ──────────────────────────────────────────────
    flow.steps(3);
    assert!(flow.app().project().sequence().is_none());
    assert!(!flow.app().project().can_export());
    flow.harness.get_by_label("영상 가져오기");
    flow.screenshot("empty");

    // 손상된 파일을 가져오면 오류를 알리고 아무것도 바뀌지 않는다.
    imports.borrow_mut().push_back(junk.clone());
    flow.click("가져오기");
    flow.until("the import error", |app| app.message().is_some());
    assert_eq!(flow.app().message().unwrap().kind, MessageKind::Error);
    assert!(flow.app().project().sequence().is_none());
    flow.screenshot("import-error");

    // ── 가져오기 ────────────────────────────────────────────────
    imports.borrow_mut().push_back(source.clone());
    flow.click("가져오기");
    flow.until("the clip to load", |app| app.project().duration() == 360);
    assert_eq!(flow.clip_count(), 1);
    assert!(flow.app().message().is_none(), "the earlier error is cleared");
    assert_eq!(flow.wait_for_frame(0), 0);
    flow.harness.get_by_label("여행 영상 원본.mp4");
    flow.screenshot("imported");

    // ── 재생: 화면이 넘어가고 오디오가 장치로 나간다 ──────────────
    flow.press(Key::Space);
    flow.until("playback to reach frame 20", |app| {
        playing(app) && app.project().playhead().0 >= 20
    });
    assert!(
        captured.lock().unwrap().iter().map(Vec::len).sum::<usize>() > 0,
        "audio reached the output device"
    );
    flow.screenshot("playing");
    flow.press(Key::Space);
    flow.until("pause", |app| !playing(app));
    let paused_at = flow.position();
    assert!((20..60).contains(&paused_at), "paused at {paused_at}");
    assert_eq!(i64::from(flow.wait_for_frame(paused_at)), paused_at);

    // ── 반복 스크러빙: 끌고 다니다 놓은 자리의 프레임이 남는다 ────────
    let start = flow.track(30);
    flow.harness.hover_at(start);
    flow.steps(1);
    flow.harness.drag_at(start);
    flow.steps(1);
    for _ in 0..3 {
        for target in [300, 80, 250, 10, 200] {
            flow.harness.hover_at(flow.track(target));
            flow.steps(1);
            assert_eq!(flow.position(), target, "the playhead follows the pointer");
            sleep(Duration::from_millis(15));
        }
    }
    flow.harness.drop_at(flow.track(200));
    flow.steps(2);
    assert_eq!(flow.wait_for_frame(200), 200);
    assert!(!playing(flow.app()));

    // 프레임 단위 이동.
    flow.press(Key::ArrowRight);
    flow.press(Key::ArrowRight);
    flow.press(Key::ArrowLeft);
    assert_eq!(flow.position(), 201);
    assert_eq!(flow.wait_for_frame(201), 201);

    // ── 두 지점 분할 ─────────────────────────────────────────────
    flow.click_at(flow.ruler(120));
    assert_eq!(flow.position(), 120);
    assert!(flow.app().project().can_split());
    flow.click("분할");
    assert_eq!(flow.clip_count(), 2);
    assert!(
        !flow.app().project().can_split(),
        "the playhead is now on a clip boundary"
    );
    flow.press(Key::S);
    assert_eq!(flow.clip_count(), 2, "splitting at a boundary does nothing");

    flow.click_at(flow.ruler(240));
    flow.press(Key::S);
    assert_eq!(flow.clip_count(), 3);
    assert_eq!(
        flow.app().project().duration(),
        360,
        "splitting does not change the length"
    );
    assert_eq!(flow.wait_for_frame(240), 240, "splitting does not change the picture");
    flow.screenshot("split-twice");

    // ── 가운데 구간 선택 후 삭제 ─────────────────────────────────
    assert!(!flow.app().project().can_delete());
    flow.click_at(flow.track(180));
    let middle = flow.app().project().sequence().unwrap().clips()[1].id;
    assert_eq!(flow.app().project().selection(), Some(middle));
    assert_eq!(flow.position(), 180);
    flow.screenshot("middle-selected");

    flow.press(Key::Delete);
    assert_eq!(flow.clip_count(), 2);
    assert_eq!(flow.app().project().duration(), 240);
    assert_eq!(flow.app().project().selection(), None);
    assert_eq!(flow.position(), 120, "the playhead moves to the seam");
    // 이음매의 프레임은 이제 소스 240이다.
    assert_eq!(flow.wait_for_frame(120), 240);
    flow.screenshot("middle-deleted");

    // ── 컷을 넘겨 미리보기 ───────────────────────────────────────
    flow.click_at(flow.ruler(105));
    assert_eq!(flow.wait_for_frame(105), 105);
    captured.lock().unwrap().clear();
    flow.press(Key::Space);
    let mut numbers: Vec<u32> = Vec::new();
    let started = Instant::now();
    while flow.position() < 135 {
        flow.harness.step();
        if let Some((seq, number)) = flow.shown() {
            let expected = if seq < 120 { seq } else { seq + 120 };
            assert_eq!(
                i64::from(number),
                expected,
                "sequence frame {seq} shows source frame {number}"
            );
            if numbers.last() != Some(&number) {
                numbers.push(number);
            }
        }
        assert!(started.elapsed() < TIMEOUT, "playback stalled at {}", flow.position());
        sleep(Duration::from_millis(4));
    }
    flow.screenshot("playing-across-the-cut");
    flow.press(Key::Space);
    flow.until("pause", |app| !playing(app));
    assert!(numbers.windows(2).all(|w| w[0] < w[1]), "{numbers:?}");
    assert!(
        numbers.iter().any(|n| (110..120).contains(n)) && numbers.iter().any(|n| (240..250).contains(n)),
        "{numbers:?}"
    );
    assert!(
        numbers.iter().all(|n| !(120..240).contains(n)),
        "a deleted frame was shown: {numbers:?}"
    );
    // 오디오도 같은 순서다: 시퀀스 105(소스 105, 7번 신호음) 다음에 시퀀스 120(소스 240, 16번).
    sleep(Duration::from_millis(60));
    let session = kit::to_mono(captured.lock().unwrap().last().expect("an audio session"));
    let bursts = kit::find_bursts(&session, 48_000);
    assert_eq!(
        bursts.iter().take(2).map(|b| b.index()).collect::<Vec<_>>(),
        [7, 16],
        "{bursts:?}"
    );
    assert!(
        bursts[0].onset <= 8 && (bursts[1].onset as i64 - 15 * 1600).abs() <= 8,
        "{bursts:?}"
    );

    // ── MP4 내보내기 ─────────────────────────────────────────────
    flow.click("MP4 내보내기");
    assert!(flow.app().is_exporting() || flow.app().message().is_some());
    flow.until("the export to finish", |app| {
        !app.is_exporting() && app.message().is_some()
    });
    let message = flow.app().message().unwrap().clone();
    assert_eq!(message.kind, MessageKind::Success, "{message:?}");
    assert_eq!(
        *suggested.borrow(),
        Some((dir.path().to_path_buf(), "여행 영상 원본 편집.mp4".to_string()))
    );
    flow.steps(2);
    flow.screenshot("exported");

    // 내보낸 파일: 소스 0~119 뒤에 240~359, 오디오 8초, 지운 구간의 신호음 없음.
    let frames = kit::decode_frame_numbers(&tools, &output);
    assert_eq!(frames, (0..120).chain(240..360).collect::<Vec<u32>>());
    let audio = kit::decode_audio_by_time(&tools, &output, 48_000);
    assert_eq!(audio.len(), 8 * 48_000);
    let indices: Vec<i64> = kit::find_bursts(&audio, 48_000).iter().map(|b| b.index()).collect();
    assert_eq!(indices, (0..8).chain(16..24).collect::<Vec<_>>());
    assert_eq!(std::fs::read(&source).unwrap(), source_bytes, "the source is untouched");

    // 같은 이름으로 다시 내보내면 덮어쓰지 않고 알린다.
    let exported_bytes = std::fs::read(&output).unwrap();
    flow.click("MP4 내보내기");
    flow.until("the refusal", |app| {
        app.message().is_some_and(|m| m.kind == MessageKind::Error)
    });
    assert!(
        flow.app().message().unwrap().text.contains("덮어쓰지 않았습니다"),
        "{:?}",
        flow.app().message()
    );
    assert_eq!(std::fs::read(&output).unwrap(), exported_bytes);
    flow.screenshot("export-refused");

    // ── 편집 중에 가져오기가 실패해도 기존 시퀀스는 그대로다 ──────────
    imports.borrow_mut().push_back(junk.clone());
    flow.click("가져오기");
    flow.until("the import error", |app| {
        app.message().is_some_and(|m| m.text.contains("읽을 수 없습니다"))
    });
    assert_eq!(flow.app().project().duration(), 240);
    assert_eq!(flow.clip_count(), 2);
    assert_eq!(flow.wait_for_frame(flow.position()), flow.position() as u32 + 120);

    // ── 다른 영상 가져오기: 확인을 받고, 취소하면 편집이 그대로다 ─────
    imports.borrow_mut().push_back(source.clone());
    flow.click("가져오기");
    flow.until("the confirmation", |app| !app.is_importing());
    flow.steps(2);
    flow.screenshot("replace-confirmation");
    flow.click("취소");
    assert_eq!(flow.app().project().duration(), 240);
    assert_eq!(flow.clip_count(), 2);

    // ── 남은 클립을 모두 지우면 빈 시퀀스가 되고 내보낼 수 없다 ───────
    for _ in 0..2 {
        flow.click_at(flow.track(5));
        assert!(flow.app().project().can_delete());
        flow.click("삭제");
    }
    assert!(flow.app().project().sequence().unwrap().is_empty());
    assert_eq!(flow.position(), 0);
    assert!(!flow.app().project().can_export());
    flow.steps(3);
    assert!(flow.shown().is_none(), "the preview is cleared");
    flow.screenshot("empty-sequence");

    // 다시 가져오면(확인 후) 새로 시작한다.
    imports.borrow_mut().push_back(source.clone());
    flow.click("가져오기");
    flow.until("the confirmation", |app| !app.is_importing());
    flow.steps(2);
    flow.click("바꾸기");
    assert_eq!(flow.app().project().duration(), 360);
    assert_eq!(flow.wait_for_frame(0), 0);
}
