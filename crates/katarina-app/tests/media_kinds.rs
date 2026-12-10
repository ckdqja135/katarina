//! 사진과 소리 파일을 실제 앱 코드로 가져와 놓고 미리 본다.

mod common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use katarina_app::{KatarinaApp, Services};
use katarina_core::FrameRate;
use katarina_testkit::{self as kit, ClipSpec};

fn until(harness: &mut egui_kittest::Harness<'static, KatarinaApp>, what: &str, done: impl Fn(&KatarinaApp) -> bool) {
    let started = Instant::now();
    loop {
        harness.step();
        if done(harness.state()) {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_sound_file_then_a_still() {
    let dir = tempfile::tempdir().unwrap();
    let tools = kit::tools();
    let music = dir.path().join("배경음.wav");
    kit::make_sound(
        &tools,
        &music,
        &ClipSpec {
            frames: 90,
            audio: Some(48_000),
            ..ClipSpec::standard()
        },
        &[],
    );
    let photo = dir.path().join("사진.png");
    kit::make_still(&tools, &photo, 77, (320, 180), &[]);

    let imports: Rc<RefCell<VecDeque<PathBuf>>> = Rc::new(RefCell::new(VecDeque::from([music, photo])));
    let services = Services {
        pick_import: Box::new({
            let imports = imports.clone();
            move || imports.borrow_mut().pop_front()
        }),
        ..common::services()
    };
    let mut harness = common::harness(services);
    harness.step();

    // 소리 파일로 시작하면 1920×1080, 23.976fps 시퀀스의 A1에 놓인다.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
    until(&mut harness, "the sound file", |app| app.project().duration() > 0);
    let seq = harness.state().project().sequence().unwrap();
    assert_eq!(seq.frame_rate(), FrameRate::new(24_000, 1001).unwrap());
    assert!(seq.video_tracks()[0].clips().is_empty());
    assert_eq!(seq.audio_tracks()[0].clips().len(), 1);
    assert_eq!(harness.state().project().duration(), 71, "3 seconds at 23.976 fps");

    // 사진을 더하고 두 번 눌러 소스 모니터에 연 뒤 처음에 덮어쓰면(.) V1에 5초(120프레임)가 놓인다.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
    until(&mut harness, "the still", |app| app.project().assets().len() == 2);
    common::double_click_item(&mut harness, "사진.png");
    assert_eq!(harness.state().focused_panel(), Some(katarina_app::dock::Panel::Source));
    assert_eq!(harness.state().project().playhead().0, 0);
    harness.key_press(Key::Period);
    harness.step();
    harness.step();
    let seq = harness.state().project().sequence().unwrap();
    let still = &seq.video_tracks()[0].clips()[0];
    assert_eq!((still.start.0, still.frames), (0, 120));
    assert_eq!(harness.state().project().duration(), 120);
    // 속성 패널은 사진이라고 보여 준다.
    harness.get_by_label("사진");

    // 미리보기에 사진이 보인다.
    until(&mut harness, "the still on screen", |app| {
        app.player_snapshot()
            .and_then(|s| s.frame.clone())
            .is_some_and(|f| kit::frame_number(&f.rgba, f.width, f.height, 4) == 77)
    });
    common::check_names(&harness);
    if std::env::var_os("KATARINA_UI_SCREENSHOTS").is_some() {
        let shots = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-screenshots");
        std::fs::create_dir_all(&shots).unwrap();
        harness.render().unwrap().save(shots.join("media-kinds.png")).unwrap();
    }
}

#[test]
fn edit_original_opens_the_chosen_clips_file_once() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("원본.mp4");
    kit::make_clip(&kit::tools(), &source, &ClipSpec::standard());
    let mut queue = Some(source.clone());
    let opened: Rc<RefCell<Vec<PathBuf>>> = Rc::new(RefCell::new(Vec::new()));
    let services = Services {
        pick_import: Box::new(move || queue.take()),
        open_path: Box::new({
            let opened = opened.clone();
            move |path: &std::path::Path| opened.borrow_mut().push(path.to_path_buf())
        }),
        ..common::services()
    };
    let mut harness = common::harness(services);
    harness.step();
    // 아무것도 고르지 않았으면 열 것이 없다.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::E);
    harness.step();
    assert!(opened.borrow().is_empty());

    harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
    until(&mut harness, "the clip to load", |app| app.project().duration() > 0);
    // 모두 선택(영상과 소리 클립)해도 같은 파일은 한 번만 연다.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::E);
    for _ in 0..3 {
        harness.step();
    }
    assert_eq!(*opened.borrow(), [source]);
    common::check_names(&harness);
}

/// 파일 ▸ 이미지 시퀀스 가져오기…: 번호 붙은 사진 하나를 고르면 그 번호부터 가장 큰 번호까지가 한 영상이 된다.
#[test]
fn numbered_stills_import_as_one_image_sequence() {
    use eframe::egui::Role;
    use egui_kittest::kittest::NodeT;
    let dir = tempfile::tempdir().unwrap();
    let tools = kit::tools();
    for n in [1, 2, 3, 5] {
        kit::make_still(
            &tools,
            &dir.path().join(format!("렌더_{n:03}.png")),
            n * 10,
            (320, 180),
            &[],
        );
    }
    let plain = dir.path().join("표지.png");
    kit::make_still(&tools, &plain, 9, (320, 180), &[]);
    let first = dir.path().join("렌더_001.png");
    let imports: Rc<RefCell<VecDeque<PathBuf>>> = Rc::new(RefCell::new(VecDeque::from([plain, first.clone()])));
    let services = Services {
        pick_import: Box::new({
            let imports = imports.clone();
            move || imports.borrow_mut().pop_front()
        }),
        ..common::services()
    };
    let mut harness = common::harness(services);
    harness.step();
    let import_sequence = |harness: &mut egui_kittest::Harness<'static, KatarinaApp>| {
        for name in ["파일", "이미지 시퀀스 가져오기…"] {
            harness
                .get_all_by_role(Role::Button)
                .find(|node| node.accesskit_node().label().is_some_and(|label| label == name))
                .unwrap_or_else(|| panic!("no menu item {name:?}"))
                .click();
            harness.step();
            harness.step();
        }
    };

    // 번호가 없는 사진은 이미지 시퀀스로 가져올 수 없다.
    import_sequence(&mut harness);
    until(&mut harness, "the refusal", |app| !app.is_importing());
    harness.step();
    let message = harness.state().message().unwrap().text.clone();
    assert!(message.contains("번호가 붙은 사진"), "{message}");
    assert!(harness.state().project().assets().is_empty());

    // 1·2·3·5번: 4번은 빠졌지만 다섯 장의 영상이다(4번 자리는 3번을 보여 준다).
    import_sequence(&mut harness);
    until(&mut harness, "the image sequence", |app| app.project().duration() > 0);
    let app = harness.state();
    let info = &app.project().assets()[0].info;
    assert_eq!(info.path, first);
    assert_eq!(info.frame_count, 5);
    assert_eq!(info.image_sequence.as_ref().unwrap().missing, [3]);
    assert_eq!(
        app.project().sequence().unwrap().frame_rate(),
        FrameRate::new(30_000, 1001).unwrap()
    );
    assert_eq!(app.project().duration(), 5);
    common::check_names(&harness);
}
