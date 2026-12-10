//! 멀티 카메라를 실제 앱으로: 클립 ▸ 멀티 카메라 소스 시퀀스 만들기…(소리로 맞추기도), 클립 ▸ 클립 병합…, 그 시퀀스를
//! 타임라인에 덮어쓰기, 보기 ▸ 멀티 카메라 보기(⇧0)의 칸 누르기·1–9·⌘1–9, 녹화(0), 클립 ▸ 멀티 카메라 ▸ 사용·펼치기·카메라
//! 편집…, 클립 ▸ 동기화….

mod common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers, Pos2, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::{KatarinaApp, Services};
use katarina_core::{AssetId, Clip, SeqFrame};
use katarina_media::FfmpegTools;
use katarina_testkit::{self as kit, ClipSpec};

struct Editor {
    harness: Harness<'static, KatarinaApp>,
    _dir: tempfile::TempDir,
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

    fn until(&mut self, what: &str, done: impl Fn(&KatarinaApp) -> bool) {
        let started = Instant::now();
        while !done(self.app()) {
            self.harness.step();
            assert!(started.elapsed() < Duration::from_secs(20), "{what} did not happen");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// 창 안 메뉴 막대에서 메뉴를 열고 항목을 고른다(항목 이름 뒤에는 단축키가 붙을 수 있다).
    fn menu(&mut self, path: &[&str]) {
        for name in path {
            // 이름이 같은 항목을 먼저 찾는다("멀티 카메라"와 "멀티 카메라 소스 시퀀스 만들기…").
            let with_shortcut = format!("{name} ");
            let label = |node: &egui_kittest::Node<'_>| node.accesskit_node().label().unwrap_or_default();
            let exact = self.harness.get_all_by_role(Role::Button).find(|n| label(n) == *name);
            exact
                .or_else(|| {
                    self.harness
                        .get_all_by_role(Role::Button)
                        .find(|n| label(n).starts_with(&with_shortcut))
                })
                .unwrap_or_else(|| panic!("no menu item {name:?}"))
                .click();
            self.steps(2);
        }
    }

    fn click_point(&mut self, p: Pos2) {
        self.harness.hover_at(p);
        self.steps(1);
        self.harness.drag_at(p);
        self.steps(1);
        self.harness.drop_at(p);
        self.steps(2);
    }

    /// V1의 `frame` 자리.
    fn lane(&self, frame: i64) -> Pos2 {
        let seq = self.app().project().sequence().unwrap();
        self.app().timeline().lane_point(seq, "V1", frame).unwrap()
    }

    fn seek(&mut self, frame: i64) {
        let p = self.app().timeline().ruler_point(frame).unwrap();
        self.click_point(p);
        assert_eq!(self.app().project().playhead(), SeqFrame(frame));
    }

    fn press(&mut self, modifiers: Modifiers, key: Key) {
        self.harness.key_press_modifiers(modifiers, key);
        self.steps(2);
    }

    /// V1의 클립들: (시작, 끝, 보이는 카메라, 사용).
    fn v1(&self) -> Vec<(i64, i64, u16, bool)> {
        let seq = self.app().project().sequence().unwrap();
        let clips: &[Clip] = seq.video_tracks()[0].clips();
        clips
            .iter()
            .map(|c| (c.start.0, c.end().0, c.camera().angle, c.camera().enabled))
            .collect()
    }

    fn last_edit(&self) -> &'static str {
        self.app().project().history().last().unwrap().label
    }

    /// 프로젝트 패널의 항목을 타임라인의 `to`에 끌어 놓는다.
    fn drag_item(&mut self, name: &str, to: Pos2) {
        let item = self.harness.get_by_role_and_label(Role::ListItem, name).rect().center();
        self.harness.hover_at(item);
        self.steps(1);
        self.harness.drag_at(item);
        self.steps(1);
        self.harness.hover_at(item + (to - item) * 0.5);
        self.steps(1);
        self.harness.hover_at(to);
        self.steps(1);
        self.harness.drop_at(to);
        self.steps(3);
    }

    /// 만들기 창에서 가도 골라(나는 골라져 있다) 두 카메라 멀티 카메라 소스 시퀀스를 만든다. `sync`는 누를 동기화
    /// 지점이다(없으면 시작 표시).
    fn create_multicam(&mut self, sync: Option<&str>) {
        self.menu(&["클립", "멀티 카메라 소스 시퀀스 만들기…"]);
        // 창은 처음 한 번은 크기만 재고 그리지 않는다.
        self.steps(2);
        self.harness.get_by_role_and_label(Role::CheckBox, "가.mp4").click();
        self.steps(2);
        if let Some(sync) = sync {
            self.harness.get_by_role_and_label(Role::RadioButton, sync).click();
            self.steps(2);
        }
        self.screenshot("create");
        self.harness.get_by_role_and_label(Role::Button, "확인").click();
        self.steps(2);
    }

    /// 만든 멀티 카메라 소스 시퀀스를 V1의 처음에 놓는다.
    fn place_multicam(&mut self) -> AssetId {
        let source = self.app().project().sequences().last().unwrap().id();
        let to = self.lane(0);
        self.drag_item("가.mp4 멀티캠", to);
        assert_eq!(self.last_edit(), "클립 놓기");
        assert_eq!(self.v1(), [(0, 360, 0, true)]);
        let placed = self.app().project().sequence().unwrap().video_tracks()[0].clips()[0].asset;
        assert_eq!(placed, source);
        source
    }

    /// `KATARINA_UI_SCREENSHOTS`가 있으면 화면이 다 그려지기를 잠깐 기다렸다가 창을 그려
    /// `ui-screenshots/multicam-{name}.png`로 남긴다.
    fn screenshot(&mut self, name: &str) {
        if std::env::var_os("KATARINA_UI_SCREENSHOTS").is_some() {
            for _ in 0..40 {
                self.harness.step();
                std::thread::sleep(Duration::from_millis(25));
            }
            let shots = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-screenshots");
            std::fs::create_dir_all(&shots).unwrap();
            let path = shots.join(format!("multicam-{name}.png"));
            self.harness.render().unwrap().save(path).unwrap();
        }
    }
}

/// 12초 영상 둘(가, 나)을 가져온 편집 화면. 가는 시퀀스의 V1·A1에 놓여 있다.
fn editor() -> Editor {
    editor_with(|tools, path, _| kit::make_clip(tools, path, &ClipSpec::standard()))
}

/// `make`(도구, 경로, 0부터의 순서)로 만든 영상 둘(가, 나)을 가져온 편집 화면.
fn editor_with(make: impl Fn(&FfmpegTools, &Path, usize)) -> Editor {
    editor_of(&["가.mp4", "나.mp4"], make)
}

/// `make`(도구, 경로, 0부터의 순서)로 만든 영상들(`names`)을 가져온 편집 화면.
fn editor_of(names: &[&str], make: impl Fn(&FfmpegTools, &Path, usize)) -> Editor {
    let dir = tempfile::tempdir().unwrap();
    let tools = kit::tools();
    let files: Vec<PathBuf> = names.iter().map(|n| dir.path().join(n)).collect();
    for (k, file) in files.iter().enumerate() {
        make(&tools, file, k);
    }
    let imports = Rc::new(RefCell::new(VecDeque::from(files)));
    let services = Services {
        pick_import: Box::new(move || imports.borrow_mut().pop_front()),
        ..common::services()
    };
    let mut e = Editor {
        harness: common::harness(services),
        _dir: dir,
    };
    e.steps(1);
    for n in 1..=names.len() {
        e.press(Modifiers::COMMAND, Key::I);
        e.until("the import", |app| {
            app.project().assets().len() == n && !app.is_importing()
        });
    }
    e.steps(2);
    e
}

#[test]
fn cameras_are_switched_cut_and_recorded_from_the_multicam_view() {
    let mut e = editor();

    // 만들기 창: 고른 항목(나중에 가져온 나)이 골라져 있다. 가도 골라 두 카메라로 만든다.
    e.create_multicam(None);
    assert_eq!(e.last_edit(), "멀티 카메라 소스 시퀀스 만들기");
    let source = e.app().project().sequences().last().unwrap();
    assert_eq!(source.name, "가.mp4 멀티캠");
    assert_eq!(source.multicam().unwrap().cameras.len(), 2);

    // 프로젝트 패널에서 V1의 처음에 끌어 놓으면 멀티 카메라 클립(카메라 1)이 된다.
    e.place_multicam();

    // ⇧0: 멀티 카메라 보기. 칸을 누르거나 숫자를 누르면 재생 헤드의 클립이 그 카메라를 보인다.
    e.seek(0);
    e.press(Modifiers::SHIFT, Key::Num0);
    e.harness.get_by_role_and_label(Role::Button, "카메라 2").click();
    e.steps(2);
    assert_eq!(e.v1(), [(0, 360, 1, true)]);
    assert_eq!(e.last_edit(), "카메라 바꾸기");
    e.press(Modifiers::NONE, Key::Num1);
    assert_eq!(e.v1(), [(0, 360, 0, true)]);
    e.screenshot("view");

    // ⌘2: 재생 헤드에서 자르고 뒤쪽을 카메라 2로.
    e.seek(100);
    e.press(Modifiers::COMMAND, Key::Num2);
    assert_eq!(e.v1(), [(0, 100, 0, true), (100, 360, 1, true)]);
    assert_eq!(e.last_edit(), "카메라로 자르기");

    // 녹화(0)를 켜고 재생하며 카메라 1을 고르고 멈추면 그 자리부터 멈춘 자리까지 카메라 1이 된다(한 번의 편집).
    let edits = e.app().project().history().len();
    e.press(Modifiers::NONE, Key::Num0);
    e.press(Modifiers::NONE, Key::Space);
    e.until("playback", |app| app.project().playhead().0 > 120);
    e.press(Modifiers::NONE, Key::Num1);
    e.until("more playback", |app| app.project().playhead().0 > 180);
    e.press(Modifiers::NONE, Key::Space);
    e.until("the recording", |app| app.project().history().len() == edits + 1);
    assert_eq!(e.last_edit(), "멀티 카메라 녹화");
    let pieces = e.v1();
    assert_eq!(pieces.len(), 4, "{pieces:?}");
    let (cut, stop) = (pieces[2].0, pieces[2].1);
    assert!(120 < cut && cut < stop && stop < 360, "{pieces:?}");
    assert_eq!(pieces[1], (100, cut, 1, true));
    assert_eq!(pieces[2].2, 0);
    assert_eq!(pieces[3], (stop, 360, 1, true));

    // 클립 ▸ 멀티 카메라 ▸ 사용을 끄면 보통 중첩 클립이 된다.
    let p = e.lane(50);
    e.click_point(p);
    e.menu(&["클립", "멀티 카메라", "✓ 사용"]);
    assert_eq!(e.v1()[0], (0, 100, 0, false));
    assert_eq!(e.last_edit(), "멀티 카메라 사용");
    common::check_names(&e.harness);
}

#[test]
fn hidden_cameras_leave_the_keys_and_flattened_clips_can_be_synchronized() {
    let mut e = editor();
    e.create_multicam(None);
    let source = e.place_multicam();

    // 카메라 편집…: 카메라 1을 숨기고 카메라 2의 이름을 바꾼다.
    let p = e.lane(50);
    e.click_point(p);
    e.menu(&["클립", "멀티 카메라", "카메라 편집…"]);
    e.steps(2);
    e.harness
        .get_by_role_and_label(Role::CheckBox, "카메라 1 보이기")
        .click();
    e.steps(1);
    e.harness
        .get_by_role_and_label(Role::TextInput, "카메라 2 이름")
        .click();
    e.steps(2);
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    e.steps(1);
    e.harness
        .get_by_role_and_label(Role::TextInput, "카메라 2 이름")
        .type_text("와이드");
    e.steps(2);
    e.screenshot("edit-cameras");
    e.harness.get_by_role_and_label(Role::Button, "확인").click();
    e.steps(2);
    assert_eq!(e.last_edit(), "카메라 편집");
    let cameras: Vec<(String, bool)> = e
        .app()
        .project()
        .sequence_by_id(source)
        .unwrap()
        .multicam()
        .unwrap()
        .cameras
        .iter()
        .map(|c| (c.name.clone(), c.enabled))
        .collect();
    assert_eq!(cameras, [("가.mp4".to_string(), false), ("와이드".to_string(), true)]);

    // 격자에는 보이는 카메라만 칸이 있고, 1은 첫 보이는 카메라(카메라 2)다.
    e.seek(0);
    e.press(Modifiers::SHIFT, Key::Num0);
    assert!(e.harness.query_by_role_and_label(Role::Button, "카메라 2").is_none());
    e.press(Modifiers::NONE, Key::Num1);
    assert_eq!(e.v1(), [(0, 360, 1, true)]);
    e.press(Modifiers::SHIFT, Key::Num0);

    // 펼치기: 멀티 카메라 클립이 보이는 카메라(나)의 원래 클립이 된다.
    e.click_point(p);
    e.menu(&["클립", "멀티 카메라", "펼치기"]);
    assert_eq!(e.last_edit(), "멀티카메라 클립 펼치기");
    let na = e.app().project().assets()[1].id;
    let seq = e.app().project().sequence().unwrap();
    let v1: Vec<(i64, i64, AssetId)> = seq.video_tracks()[0]
        .clips()
        .iter()
        .map(|c| (c.start.0, c.end().0, c.asset))
        .collect();
    assert_eq!(v1, [(0, 360, na)]);

    // 클립 ▸ 동기화…: V2의 200쯤에 놓은 가를 시작 표시로 맞추면 기준(V1의 나)과 같은 자리로 온다. 소리도 따라온다.
    let to = e.app().timeline().lane_point(seq, "V2", 200).unwrap();
    e.drag_item("가.mp4", to);
    let v2_start = |e: &Editor| {
        e.app().project().sequence().unwrap().video_tracks()[1].clips()[0]
            .start
            .0
    };
    assert!((195..=205).contains(&v2_start(&e)), "{}", v2_start(&e));
    e.click_point(p);
    e.press(Modifiers::COMMAND, Key::A);
    e.menu(&["클립", "동기화…"]);
    e.steps(2);
    // Esc는 창을 닫는다(창 뒤의 단축키, 여기서는 선택 해제가 가져가지 않는다).
    let chosen = e.app().project().selection().len();
    e.press(Modifiers::NONE, Key::Escape);
    assert!(e.harness.query_by_role_and_label(Role::Button, "확인").is_none());
    assert_eq!(e.app().project().selection().len(), chosen);
    e.menu(&["클립", "동기화…"]);
    e.steps(2);
    e.screenshot("synchronize");
    e.harness.get_by_role_and_label(Role::Button, "확인").click();
    e.steps(2);
    assert_eq!(e.last_edit(), "동기화");
    assert_eq!(v2_start(&e), 0);
    let seq = e.app().project().sequence().unwrap();
    let moved = &seq.video_tracks()[1].clips()[0];
    let partner = seq.clips().find(|c| c.link == moved.link && c.id != moved.id).unwrap();
    assert_eq!(partner.start.0, 0);

    // 오프셋 12: 기준(V1의 나)이 아닌 가는 맞춘 자리에서 12프레임 뒤에 놓인다.
    let offset = |e: &mut Editor| {
        e.menu(&["클립", "동기화…"]);
        e.steps(2);
        e.harness.get_by_role_and_label(Role::SpinButton, "오프셋").click();
        e.steps(2);
        e.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
        e.steps(1);
        e.harness
            .get_by_role_and_label(Role::SpinButton, "오프셋")
            .type_text("12");
        e.steps(1);
        e.harness.key_press(Key::Tab);
        e.steps(2);
    };
    offset(&mut e);
    e.harness.get_by_role_and_label(Role::Button, "확인").click();
    e.steps(2);
    assert_eq!(v2_start(&e), 12);
    // 기준 트랙을 V2로 하면 가는 그대로 있고 나가 거기서 12프레임 뒤(24)로 간다.
    offset(&mut e);
    e.harness.get_by_role_and_label(Role::ComboBox, "기준 트랙").click();
    e.steps(2);
    e.harness.query_all_by_label("V2").last().unwrap().click();
    e.steps(2);
    // 클립 마커를 고르면 마커 이름을 적는 칸이 나온다.
    assert!(
        e.harness
            .query_by_role_and_label(Role::TextInput, "마커 이름")
            .is_none()
    );
    e.harness.get_by_label("클립 마커").click();
    e.steps(2);
    e.harness.get_by_role_and_label(Role::TextInput, "마커 이름");
    e.screenshot("synchronize-options");
    e.harness.get_by_label("시작 표시").click();
    e.steps(2);
    e.harness.get_by_role_and_label(Role::Button, "확인").click();
    e.steps(2);
    assert_eq!(v2_start(&e), 12);
    assert_eq!(
        e.app().project().sequence().unwrap().video_tracks()[0].clips()[0]
            .start
            .0,
        24
    );
    common::check_names(&e.harness);
}

#[test]
fn more_than_sixteen_cameras_are_paged_in_the_multicam_view() {
    // 카메라 17대: 한 영상을 만들어 이름만 바꿔 쓴다.
    let names: Vec<String> = (1..=17).map(|k| format!("c{k:02}.mp4")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut e = editor_of(&names, |tools, path, k| {
        let first = path.with_file_name("c01.mp4");
        if k == 0 {
            kit::make_clip(tools, path, &ClipSpec::standard());
        } else {
            std::fs::copy(first, path).unwrap();
        }
    });
    // 프로젝트 패널에서 항목을 모두 고르면(하나를 누르고 ⌘A) 만들기 창에 영상이 모두 골라져 있다.
    let p = e
        .harness
        .get_by_role_and_label(Role::ListItem, "c01.mp4")
        .rect()
        .center();
    e.click_point(p);
    e.press(Modifiers::COMMAND, Key::A);
    e.menu(&["클립", "멀티 카메라 소스 시퀀스 만들기…"]);
    e.steps(2);
    e.harness.get_by_role_and_label(Role::Button, "확인").click();
    e.steps(2);
    assert_eq!(e.last_edit(), "멀티 카메라 소스 시퀀스 만들기");
    let source = e.app().project().sequences().last().unwrap();
    assert_eq!(source.multicam().unwrap().cameras.len(), 17);
    let to = e.lane(0);
    e.drag_item("c01.mp4 멀티캠", to);
    assert_eq!(e.v1(), [(0, 360, 0, true)]);

    // ⇧0: 첫 쪽에는 카메라 1–16이 있다. 다음 쪽으로 넘기면 카메라 17이 보이고, 숫자 1은 그 쪽의 첫 칸이다.
    e.seek(0);
    e.press(Modifiers::SHIFT, Key::Num0);
    let has = |e: &Editor, name: &str| e.harness.query_by_role_and_label(Role::Button, name).is_some();
    assert!(has(&e, "카메라 16") && !has(&e, "카메라 17"));
    e.harness.get_by_role_and_label(Role::Button, "다음 카메라 쪽").click();
    e.steps(2);
    assert!(has(&e, "카메라 17") && !has(&e, "카메라 1"));
    e.screenshot("pages");
    e.press(Modifiers::NONE, Key::Num1);
    assert_eq!(e.v1(), [(0, 360, 16, true)]);
    e.harness.get_by_role_and_label(Role::Button, "이전 카메라 쪽").click();
    e.steps(2);
    e.harness.get_by_role_and_label(Role::Button, "카메라 2").click();
    e.steps(2);
    assert_eq!(e.v1(), [(0, 360, 1, true)]);
    common::check_names(&e.harness);
}

/// 소리만 같은 두 카메라: 가는 처음부터, 나는 2초 늦게 녹음을 시작했다(10초 영상, 분홍 잡음).
fn noisy(tools: &FfmpegTools, path: &Path, k: usize) {
    let sound = ["atrim=0:10", "atrim=2:12,asetpts=PTS-STARTPTS,volume=0.5"][k];
    kit::run(
        Command::new(&tools.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg("color=c=gray:s=320x180:r=30:d=10")
            .args(["-f", "lavfi", "-i", "anoisesrc=d=12:c=pink:r=48000:a=0.3:s=5"])
            .args([
                "-af",
                sound,
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-shortest",
            ])
            .arg(path),
    );
}

#[test]
fn cameras_are_lined_up_by_their_sound() {
    let mut e = editor_with(noisy);
    e.create_multicam(Some("오디오"));
    e.until("the audio sync", |app| {
        app.project()
            .history()
            .last()
            .is_some_and(|h| h.label == "멀티 카메라 소스 시퀀스 만들기")
    });
    let source = e.app().project().sequences().last().unwrap();
    let starts: Vec<i64> = source.video_tracks().iter().map(|t| t.clips()[0].start.0).collect();
    // 나의 처음은 가의 2초(60프레임)와 같은 순간이다.
    assert_eq!(starts, [0, 60]);
}

#[test]
fn a_video_and_its_separate_sound_are_merged_into_one_clip() {
    // 가는 영상, 나는 따로 녹음한 소리(소리만 있는 파일).
    let mut e = editor_with(|tools, path, k| match k {
        0 => kit::make_clip(tools, path, &ClipSpec::standard()),
        _ => kit::make_sound(tools, path, &ClipSpec::standard(), &["-c:a", "aac"]),
    });
    e.menu(&["클립", "클립 병합…"]);
    e.steps(2);
    // 고른 항목(나중에 가져온 나)만으로는 병합할 수 없다: 가도 고른다.
    let ok = |e: &Editor| {
        e.harness
            .get_by_role_and_label(Role::Button, "확인")
            .accesskit_node()
            .is_disabled()
    };
    assert!(ok(&e));
    e.harness.get_by_role_and_label(Role::CheckBox, "가.mp4").click();
    e.steps(2);
    assert!(!ok(&e));
    e.harness
        .get_by_role_and_label(Role::CheckBox, "AV 클립에서 오디오 제거")
        .click();
    e.steps(2);
    e.screenshot("merge");
    common::check_names(&e.harness);
    e.harness.get_by_role_and_label(Role::Button, "확인").click();
    e.steps(2);
    assert_eq!(e.last_edit(), "클립 병합");
    let merged = e.app().project().sequences().last().unwrap();
    let id = merged.id();
    assert!(merged.is_merged());
    assert_eq!(merged.name, "가.mp4 - 병합됨");
    // 영상 클립의 소리는 빼고 따로 녹음한 소리만: V1에 가, A1에 나.
    assert_eq!((merged.video_tracks().len(), merged.audio_tracks().len()), (1, 1));
    let sound = &merged.audio_tracks()[0].clips()[0];
    assert_eq!(e.app().project().asset(sound.asset).unwrap().name(), "나.mp4");
    assert_eq!(merged.video_tracks()[0].clips()[0].link, sound.link);

    // 프로젝트 패널에서 타임라인에 놓으면 한 클립이다.
    let to = e.lane(0);
    e.drag_item("가.mp4 - 병합됨", to);
    assert_eq!(e.last_edit(), "클립 놓기");
    let seq = e.app().project().sequence().unwrap();
    assert_eq!(seq.video_tracks()[0].clips()[0].asset, id);
}
