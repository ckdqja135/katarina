//! 실제 앱 코드를 화면 없이 구동해 전체 흐름을 검증한다.
//!
//! 패널 배치 → 가져오기 → 재생 → 반복 스크러빙 → 두 지점 분할(편집점 추가, 자르기 도구)
//! → 가운데 삭제 → 컷을 넘겨 미리보기 → MP4 내보내기 → 결과 판독.
//!
//! 창, 운영체제 파일 대화상자, 실제 오디오 장치만 대체한다(각각 테스트
//! 하네스, 정해 둔 경로, 가상 장치). 메뉴·단추·단축키·타임라인 입력과 그 뒤의
//! 편집·재생·내보내기는 앱이 실제로 쓰는 코드다. macOS 시스템 메뉴 막대 대신
//! 다른 운영체제처럼 창 안 메뉴 막대를 쓴다.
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

use eframe::egui::{self, Key, Modifiers, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::dock::Panel;
use katarina_app::timeline::Tool;
use katarina_app::{KatarinaApp, MessageKind, Mode, Services};
use katarina_media::{AudioBackend, SimulatedAudio};
use katarina_testkit::{self as kit, ClipSpec};

mod common;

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
                // 미리보기가 멈췄을 때 어디서 멈췄는지 보이도록 플레이어 상태를 함께 남긴다.
                let snapshot = self.app().player_snapshot().map(|s| {
                    (
                        s.position,
                        s.playing,
                        s.frame.as_ref().map(|f| f.seq_frame),
                        s.error.clone(),
                    )
                });
                panic!(
                    "timed out waiting for {what}; message: {:?}; player: {snapshot:?}",
                    self.app().message()
                );
            }
            sleep(Duration::from_millis(4));
        }
    }

    /// 단계마다 위젯 이름을 확인하고, 원하면 화면을 저장한다.
    fn screenshot(&mut self, name: &str) {
        common::check_names(&self.harness);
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

    fn chord(&mut self, modifiers: Modifiers, key: Key) {
        self.harness.key_press_modifiers(modifiers, key);
        self.steps(2);
    }

    /// 창 안 메뉴 막대에서 메뉴를 열고 항목을 고른다.
    fn menu(&mut self, path: &[&str]) {
        for name in path {
            // 상단 바의 모드 탭(편집)과 겹치지 않게 단추만 찾는다. 메뉴 항목의 이름 뒤에는
            // 단축키가 붙는다("가져오기… Ctrl+I").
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
        self.steps(1);
    }

    /// 상단 바의 모드 탭.
    fn mode_tab(&mut self, name: &str) {
        self.harness.get_by_role_and_label(Role::Tab, name).click();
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
        self.app()
            .project()
            .sequence()
            .map_or(0, |s| s.video_tracks()[0].clips().len())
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

impl Flow {
    /// 화면이 시퀀스 위치 `seq`에서 소스 프레임 `number`를 보여 줄 때까지 기다린다.
    /// 재생 헤드가 그대로인 편집 뒤에는 새 프레임이 올 때까지 직전 프레임이 남아 있다.
    fn wait_for_picture(&mut self, seq: i64, number: u32) {
        self.until(&format!("source frame {number} at {seq}"), |app| {
            shown(app) == Some((seq, number))
        });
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
    let cafe = dir.path().join("카페.mp4");
    kit::make_clip(
        &tools,
        &cafe,
        &ClipSpec {
            frames: 90,
            ..ClipSpec::standard()
        },
    );
    let junk = dir.path().join("영상 아님.mp4");
    std::fs::write(&junk, b"not a video").unwrap();
    // FilmCraft와 같이 파일 이름은 시퀀스 이름이고, 저장하지 않은 프로젝트는 기본 폴더에 쓴다.
    let output = dir.path().join("시퀀스 01.mp4");
    let source_bytes = std::fs::read(&source).unwrap();

    // 대화상자 대신: 가져오기는 정해 둔 순서대로, 내보내기는 정해 둔 경로로.
    let imports: Rc<RefCell<VecDeque<PathBuf>>> = Rc::new(RefCell::new(VecDeque::new()));
    let captured: Arc<Mutex<Vec<Vec<f32>>>> = Arc::default();
    let project_file = dir.path().join("편집.katarina");
    let services = Services {
        pick_import: Box::new({
            let imports = imports.clone();
            move || imports.borrow_mut().pop_front()
        }),
        pick_open_project: Box::new({
            let project_file = project_file.clone();
            move || Some(project_file.clone())
        }),
        pick_save_project: Box::new({
            let project_file = project_file.clone();
            move |_: &str| Some(project_file.clone())
        }),
        audio: AudioBackend::Simulated(SimulatedAudio {
            sample_rate: 48_000,
            captured: captured.clone(),
        }),
        export_folder: Some(dir.path().to_path_buf()),
        ..common::services()
    };

    let shots = std::env::var_os("KATARINA_UI_SCREENSHOTS").map(|_| {
        let shots = Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-screenshots");
        let _ = std::fs::remove_dir_all(&shots);
        std::fs::create_dir_all(&shots).unwrap();
        shots
    });
    let harness = common::harness(services);
    let mut flow = Flow {
        harness,
        shots,
        shot: 0,
    };

    // ── 빈 프로젝트: FilmCraft 편집 작업 영역의 패널이 모두 있다 ─────────
    flow.steps(3);
    assert_eq!(flow.app().mode(), Mode::Edit);
    let panels = flow.app().panels();
    for panel in [
        Panel::Source,
        Panel::EffectControls,
        Panel::Program,
        Panel::Properties,
        Panel::EssentialGraphics,
        Panel::Text,
        Panel::Project,
        Panel::MediaBrowser,
        Panel::Info,
        Panel::Effects,
        Panel::Markers,
        Panel::History,
        Panel::Tools,
        Panel::Timeline,
        Panel::AudioMeters,
    ] {
        assert!(panels.contains(&panel), "{panel:?} is missing from {panels:?}");
    }
    assert_eq!(panels.len(), 15, "{panels:?}");
    assert!(flow.app().project().sequence().is_none());
    assert!(!flow.app().project().can_export());
    flow.screenshot("empty");

    // Shift+숫자로 패널을 앞으로 가져온다.
    flow.chord(Modifiers::SHIFT, Key::Num5);
    assert_eq!(flow.app().focused_panel(), Some(Panel::EffectControls));
    flow.chord(Modifiers::SHIFT, Key::Num1);
    assert_eq!(flow.app().focused_panel(), Some(Panel::Project));

    // 손상된 파일을 가져오면(파일 ▸ 가져오기…) 오류를 알리고 아무것도 바뀌지 않는다.
    imports.borrow_mut().push_back(junk.clone());
    flow.menu(&["파일", "가져오기…"]);
    flow.until("the import error", |app| app.message().is_some());
    assert_eq!(flow.app().message().unwrap().kind, MessageKind::Error);
    assert!(flow.app().project().sequence().is_none());
    flow.screenshot("import-error");

    // ── 가져오기: 홈 → 가져오기 화면의 카드 ──────────────────────────
    flow.click("홈");
    assert_eq!(flow.app().mode(), Mode::Import);
    flow.screenshot("import-page");
    imports.borrow_mut().push_back(source.clone());
    flow.click("파일 찾아보기…");
    flow.until("the clip to load", |app| app.project().duration() == 360);
    assert_eq!(flow.app().mode(), Mode::Edit, "a loaded clip opens the editing screen");
    assert_eq!(flow.clip_count(), 1);
    assert!(flow.app().message().is_none(), "the earlier error is cleared");
    assert_eq!(flow.wait_for_frame(0), 0);
    flow.harness.get_by_role_and_label(Role::ListItem, "여행 영상 원본.mp4");
    flow.screenshot("imported");

    // 타임라인 확대(=)·축소(-)·맞춤(\).
    assert!(flow.app().timeline().is_fit());
    flow.press(Key::Equals);
    flow.press(Key::Equals);
    assert!(!flow.app().timeline().is_fit());
    flow.press(Key::Minus);
    assert!(!flow.app().timeline().is_fit());
    flow.press(Key::Backslash);
    assert!(flow.app().timeline().is_fit());

    // ── 재생: 화면이 넘어가고 오디오가 장치로 나간다 ──────────────
    flow.press(Key::Space);
    flow.until("playback to reach frame 20", |app| {
        playing(app) && app.project().playhead().0 >= 20
    });
    assert!(
        captured.lock().unwrap().iter().map(Vec::len).sum::<usize>() > 0,
        "audio reached the output device"
    );
    // 오디오 미터: 장치로 나간 신호음(−6dBFS, 0.5초마다)이 막대의 최고점에 보이고,
    // 통합 음량이 잡힌다.
    flow.until("the meters to move", |app| {
        app.meter_levels().iter().all(|m| m[1] > -12.0) && app.loudness()[2].is_finite()
    });
    let [_, _, integrated, true_peak] = flow.app().loudness();
    assert!((-30.0..-6.0).contains(&integrated), "{integrated} LUFS");
    assert!((-7.0..-5.0).contains(&true_peak), "{true_peak} dBTP");
    flow.screenshot("playing");
    flow.press(Key::Space);
    flow.until("pause", |app| !playing(app));
    let paused_at = flow.position();
    assert!((20..60).contains(&paused_at), "paused at {paused_at}");
    assert_eq!(i64::from(flow.wait_for_frame(paused_at)), paused_at);

    // ── 반복 스크러빙: 눈금자를 끌고 다니다 놓은 자리의 프레임이 남는다 ────────
    let start = flow.ruler(30);
    flow.harness.hover_at(start);
    flow.steps(1);
    flow.harness.drag_at(start);
    flow.steps(1);
    assert_eq!(flow.position(), 30, "pressing the ruler moves the playhead");
    for _ in 0..3 {
        for target in [300, 80, 250, 10, 200] {
            flow.harness.hover_at(flow.ruler(target));
            flow.steps(1);
            assert_eq!(flow.position(), target, "the playhead follows the pointer");
            sleep(Duration::from_millis(15));
        }
    }
    flow.harness.drop_at(flow.ruler(200));
    flow.steps(2);
    assert_eq!(flow.wait_for_frame(200), 200);
    assert!(!playing(flow.app()));

    // 프레임 단위 이동: ← → 는 1프레임, Shift+← → 는 5프레임.
    flow.press(Key::ArrowRight);
    flow.press(Key::ArrowRight);
    flow.press(Key::ArrowLeft);
    assert_eq!(flow.position(), 201);
    flow.chord(Modifiers::SHIFT, Key::ArrowRight);
    assert_eq!(flow.position(), 206);
    flow.chord(Modifiers::SHIFT, Key::ArrowLeft);
    assert_eq!(flow.position(), 201);
    assert_eq!(flow.wait_for_frame(201), 201);

    // ── 두 지점 분할: 시퀀스 ▸ 편집점 추가, 그리고 자르기 도구 ─────────
    flow.click_at(flow.ruler(120));
    assert_eq!(flow.position(), 120);
    assert!(flow.app().project().can_add_edit());
    flow.menu(&["시퀀스", "편집점 추가"]);
    assert_eq!(flow.clip_count(), 2);
    assert!(
        !flow.app().project().can_add_edit(),
        "the playhead is now on a clip boundary"
    );
    flow.chord(Modifiers::COMMAND, Key::K);
    assert_eq!(flow.clip_count(), 2, "adding an edit at a boundary does nothing");

    flow.press(Key::C);
    assert_eq!(flow.app().tool(), Tool::Razor);
    flow.click_at(flow.track(240));
    assert_eq!(flow.clip_count(), 3, "the razor cuts where it is clicked");
    assert_eq!(flow.position(), 120, "the razor does not move the playhead");
    flow.press(Key::V);
    assert_eq!(flow.app().tool(), Tool::Selection);
    assert_eq!(
        flow.app().project().duration(),
        360,
        "splitting does not change the length"
    );

    // ↓ ↑ 는 다음·이전 편집 지점(클립 경계와 시퀀스 끝)으로 간다.
    flow.press(Key::ArrowDown);
    assert_eq!(flow.position(), 240);
    flow.press(Key::ArrowDown);
    assert_eq!(flow.position(), 360);
    flow.press(Key::ArrowUp);
    assert_eq!(flow.position(), 240);
    assert_eq!(flow.wait_for_frame(240), 240, "splitting does not change the picture");
    flow.screenshot("split-twice");

    // ── 가운데 구간 선택 후 삭제 ─────────────────────────────────
    assert!(!flow.app().project().can_delete());
    flow.click_at(flow.track(180));
    let middle = flow.app().project().sequence().unwrap().video_tracks()[0].clips()[1].id;
    assert_eq!(flow.app().project().selection().first(), Some(&middle));
    assert_eq!(
        flow.app().project().selection().len(),
        2,
        "the linked sound is selected too"
    );
    assert_eq!(flow.position(), 240, "selecting a clip does not move the playhead");
    flow.screenshot("middle-selected");

    // Delete는 지우기: 자리를 비워 두고 간격은 검은 화면이다.
    flow.press(Key::Delete);
    assert_eq!(flow.clip_count(), 2);
    assert_eq!(flow.app().project().duration(), 360);
    assert!(flow.app().project().selection().is_empty());
    assert_eq!(flow.position(), 240, "the playhead stays");
    flow.click_at(flow.ruler(181));
    flow.until("the black gap", |app| {
        app.player_snapshot()
            .and_then(|s| s.frame.clone())
            .is_some_and(|f| f.seq_frame.0 == 181 && f.rgba.as_chunks::<4>().0.iter().all(|p| p[..3] == [0, 0, 0]))
    });
    flow.screenshot("middle-cleared");
    flow.chord(Modifiers::COMMAND, Key::Z);
    assert_eq!(flow.clip_count(), 3);
    flow.click_at(flow.track(180));
    assert_eq!(flow.app().project().selection().len(), 2);

    // Shift+Delete는 리플 삭제: 뒤 클립을 앞으로 당긴다.
    flow.chord(Modifiers::SHIFT, Key::Delete);
    assert_eq!(flow.clip_count(), 2);
    assert_eq!(flow.app().project().duration(), 240);
    assert!(flow.app().project().selection().is_empty());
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

    // ── MP4 내보내기: ⌘M으로 내보내기 화면 → 내보내기 ──────────────────
    flow.chord(Modifiers::COMMAND, Key::M);
    assert_eq!(flow.app().mode(), Mode::Export);
    flow.screenshot("export-page");
    flow.harness.get_by_role_and_label(Role::Button, "내보내기").click();
    flow.steps(3);
    assert!(flow.app().is_exporting() || flow.app().message().is_some());
    flow.until("the export to finish", |app| {
        !app.is_exporting() && app.message().is_some()
    });
    let message = flow.app().message().unwrap().clone();
    assert_eq!(message.kind, MessageKind::Success, "{message:?}");
    assert!(output.is_file(), "{message:?}");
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
    flow.harness.get_by_role_and_label(Role::Button, "내보내기").click();
    flow.steps(3);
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

    // ── 편집 화면에서 가져오기가 실패해도 시퀀스는 그대로다 ──────────────
    flow.mode_tab("편집");
    assert_eq!(flow.app().mode(), Mode::Edit);
    imports.borrow_mut().push_back(junk.clone());
    flow.chord(Modifiers::COMMAND, Key::I);
    flow.until("the import error", |app| {
        app.message().is_some_and(|m| m.text.contains("읽을 수 없습니다"))
    });
    assert_eq!(flow.app().project().duration(), 240);
    assert_eq!(flow.clip_count(), 2);
    assert_eq!(flow.wait_for_frame(flow.position()), flow.position() as u32 + 120);

    // ── 두 번째 영상은 프로젝트에 더해지고, 고른 뒤 ,(삽입)로 재생 헤드에 넣는다 ──
    imports.borrow_mut().push_back(cafe.clone());
    flow.chord(Modifiers::COMMAND, Key::I);
    flow.until("the second clip in the project", |app| {
        app.project().assets().len() == 2
    });
    assert_eq!(
        flow.app().project().duration(),
        240,
        "importing does not touch the sequence"
    );
    assert!(flow.app().message().unwrap().text.contains("프로젝트에 더했습니다"));
    flow.click_at(flow.ruler(60));
    // 두 번 눌러 소스 모니터에 열고, 소스 전체를 재생 헤드에 삽입한다.
    common::double_click_item(&mut flow.harness, "카페.mp4");
    assert_eq!(flow.app().focused_panel(), Some(Panel::Source));
    assert_eq!(flow.position(), 60, "opening a source does not move the sequence");
    flow.press(Key::Comma);
    assert_eq!(flow.app().project().duration(), 330);
    assert_eq!(
        flow.position(),
        150,
        "the playhead goes to the end of the inserted clip"
    );
    assert_eq!(flow.clip_count(), 4);
    assert_eq!(flow.wait_for_frame(150), 60, "the clips after the insert moved");
    flow.click_at(flow.ruler(60));
    assert_eq!(
        flow.wait_for_frame(60),
        0,
        "the inserted clip starts at its first frame"
    );
    flow.screenshot("inserted");

    // ⌘Z와 ⇧⌘Z, 그리고 작업 내역 패널.
    flow.chord(Modifiers::COMMAND, Key::Z);
    assert_eq!(flow.app().project().duration(), 240);
    flow.wait_for_picture(60, 60);
    flow.chord(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    assert_eq!(flow.app().project().duration(), 330);
    flow.menu(&["창", "작업 내역"]);
    assert_eq!(flow.app().focused_panel(), Some(Panel::History));
    flow.harness.get_by_role_and_label(Role::ListItem, "리플 삭제").click();
    flow.steps(2);
    assert_eq!(
        flow.app().project().duration(),
        240,
        "back to the state after the ripple delete"
    );
    flow.screenshot("history");
    flow.harness.get_by_role_and_label(Role::ListItem, "삽입").click();
    flow.steps(2);
    assert_eq!(flow.app().project().duration(), 330);

    // ── 저장하고, 바꾸고, 저장하지 않은 채 다시 연다 ──────────────────────
    flow.chord(Modifiers::COMMAND, Key::S);
    assert_eq!(flow.app().project_path(), Some(project_file.as_path()));
    assert_eq!(flow.app().title(), "편집");
    assert!(project_file.is_file());
    flow.click_at(flow.ruler(20));
    flow.chord(Modifiers::COMMAND, Key::K);
    assert_eq!(flow.clip_count(), 5);
    assert_eq!(flow.app().title(), "편집 - 편집됨");
    flow.menu(&["파일", "프로젝트 열기…"]);
    assert!(flow.app().is_asking(), "unsaved changes are asked about first");
    flow.screenshot("unsaved-changes");
    flow.click("저장 안 함");
    assert!(!flow.app().is_asking());
    assert_eq!(flow.clip_count(), 4, "the saved project is open again");
    assert_eq!(flow.app().project().duration(), 330);
    assert_eq!(flow.app().title(), "편집");
    flow.wait_for_picture(60, 0);

    // ── 원본을 옮긴 뒤 열면 다시 찾게 한다 ──────────────────────────
    // 같은 이름으로 다른 폴더에 옮긴다(이름이 다르면 미디어 연결이 기본으로 거절한다).
    let moved = dir.path().join("옮긴 폴더").join(cafe.file_name().unwrap());
    std::fs::create_dir(moved.parent().unwrap()).unwrap();
    std::fs::rename(&cafe, &moved).unwrap();
    flow.menu(&["파일", "프로젝트 열기…"]);
    assert!(flow.app().is_linking_media(), "the missing file is reported");
    assert!(flow.app().project().is_missing(flow.app().project().assets()[1].id));
    flow.screenshot("missing-media");
    imports.borrow_mut().push_back(moved.clone());
    flow.click("찾기…");
    flow.until("the relink", |app| !app.is_linking_media());
    assert_eq!(flow.app().project().assets()[1].info.path, moved);
    assert_eq!(flow.app().title(), "편집 - 편집됨");
    // 옮긴 파일에서 실제로 디코딩한다.
    flow.click_at(flow.ruler(70));
    flow.wait_for_picture(70, 10);
    assert!(flow.app().player_snapshot().unwrap().error.is_none());

    // ── 클립을 모두 지우면 빈 시퀀스가 되고 내보낼 수 없다 ─────────────────
    while flow.clip_count() > 0 {
        // 첫 클립의 가운데를 누른다(끝을 누르면 클립이 아니라 편집점을 고른다).
        let middle = {
            let seq = flow.app().project().sequence().unwrap();
            let first = &seq.video_tracks()[0].clips()[0];
            first.start.0 + first.frames / 2
        };
        flow.click_at(flow.track(middle));
        assert!(flow.app().project().can_delete());
        flow.chord(Modifiers::SHIFT, Key::Delete);
    }
    assert!(flow.app().project().sequence().unwrap().is_empty());
    assert_eq!(flow.position(), 0);
    assert!(!flow.app().project().can_export());
    flow.steps(3);
    assert!(flow.shown().is_none(), "the preview is cleared");
    flow.screenshot("empty-sequence");

    // ── 새 프로젝트(⌥⌘N): 저장하지 않은 변경을 묻고, 빈 프로젝트로 시작한다 ──────
    flow.chord(Modifiers::COMMAND | Modifiers::ALT, Key::N);
    assert!(flow.app().is_asking());
    flow.click("저장 안 함");
    assert!(flow.app().project().sequence().is_none());
    assert!(flow.app().project().assets().is_empty());
    assert_eq!(flow.app().project_path(), None);
    assert_eq!(flow.app().title(), "제목 없음");

    // ── 창 ▸ 작업 영역 ▸ 저장된 레이아웃으로 재설정 ─────────────────
    flow.menu(&["창", "작업 영역", "저장된 레이아웃으로 재설정"]);
    assert_eq!(flow.app().panels().len(), 15);
    assert_eq!(flow.app().mode(), Mode::Edit);

    // ── 창을 닫을 때도 저장하지 않은 변경을 묻는다 ─────────────────────
    imports.borrow_mut().push_back(source.clone());
    flow.chord(Modifiers::COMMAND, Key::I);
    flow.until("the import", |app| app.project().sequence().is_some());
    let commands = |flow: &Flow| {
        flow.harness
            .output()
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map_or_else(Vec::new, |v| v.commands.clone())
    };
    let request_close = |flow: &mut Flow| {
        flow.harness
            .input_mut()
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .events
            .push(egui::ViewportEvent::Close);
        flow.harness.step();
    };
    request_close(&mut flow);
    assert!(
        commands(&flow).contains(&egui::ViewportCommand::CancelClose),
        "the window stays open"
    );
    flow.steps(1);
    assert!(flow.app().is_asking());
    flow.click("취소");
    assert!(!flow.app().is_asking());
    request_close(&mut flow);
    flow.steps(1);
    // 누른 프레임의 출력을 본다(하네스는 입력 하나마다 한 프레임을 돌린다).
    flow.harness.get_by_label("저장 안 함").click();
    flow.harness.step();
    assert!(
        commands(&flow).contains(&egui::ViewportCommand::Close),
        "{:?}",
        commands(&flow)
    );
}
