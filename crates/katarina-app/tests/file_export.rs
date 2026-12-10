//! 파일 ▸ 내보내기 ▸ EDL…, Avid Log Exchange…, 자막…: 메뉴로 골라 저장할 곳에 쓴다. 이미 있는 파일은 덮어쓰지
//! 않는다.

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
use katarina_testkit::{self as kit, ClipSpec};

struct Editor {
    harness: Harness<'static, KatarinaApp>,
    /// 저장 대화상자가 받은 (종류, 확장자, 제안한 이름).
    asked: Rc<RefCell<Vec<(String, String, String)>>>,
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

    fn says(&self, kind: MessageKind, part: &str) {
        let message = self.app().message().expect("a message");
        assert!(message.kind == kind && message.text.contains(part), "{message:?}");
    }
}

#[test]
fn edl_ale_and_captions_are_written_from_the_file_menu() {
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
    let imports: Rc<RefCell<VecDeque<PathBuf>>> = Rc::new(RefCell::new(VecDeque::from([source.clone()])));
    let asked = Rc::new(RefCell::new(Vec::new()));
    let folder = dir.path().to_path_buf();
    let services = Services {
        pick_import: Box::new(move || imports.borrow_mut().pop_front()),
        pick_save_file: Box::new({
            let asked = asked.clone();
            move |kind: &str, ext: &str, name: &str| {
                asked.borrow_mut().push((kind.into(), ext.into(), name.into()));
                Some(folder.join(name))
            }
        }),
        ..common::services()
    };
    let mut harness = common::harness(services);
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
    let started = Instant::now();
    while harness.state().project().duration() != 30 {
        harness.step();
        assert!(started.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut e = Editor { harness, asked };

    // EDL: 시퀀스 이름, 영상과 소리가 한 이벤트(B).
    e.menu(&["파일", "내보내기", "EDL…"]);
    let edl_path = dir.path().join("시퀀스 01.edl");
    e.says(MessageKind::Success, "시퀀스 01.edl 내보냄");
    let edl = std::fs::read_to_string(&edl_path).unwrap();
    assert!(
        edl.starts_with("TITLE: 시퀀스 01\nFCM: NON-DROP FRAME\n\n001  __       B     C  "),
        "{edl}"
    );
    assert!(
        edl.contains("* SOURCE FILE: 원본.mp4\n"),
        "relative to the EDL folder: {edl}"
    );
    // 같은 이름이 있으면 덮어쓰지 않는다.
    e.menu(&["파일", "내보내기", "EDL…"]);
    e.says(MessageKind::Error, "덮어쓰지 않았습니다");
    assert_eq!(std::fs::read_to_string(&edl_path).unwrap(), edl);

    // ALE: 프로젝트 이름(저장하지 않았으면 제목 없음).
    e.menu(&["파일", "내보내기", "Avid Log Exchange…"]);
    let ale = std::fs::read_to_string(dir.path().join("제목 없음.ale")).unwrap();
    assert!(ale.contains("원본.mp4\tVA1A2\t00:00:00:00\t00:00:01:00\t"), "{ale}");

    // 자막…: 자막 트랙이 생기면 쓸 수 있다. WebVTT를 고른다.
    e.harness
        .key_press_modifiers(Modifiers::COMMAND | Modifiers::ALT, Key::C);
    e.steps(2);
    e.menu(&["파일", "내보내기", "자막…"]);
    common::check_names(&e.harness);
    e.harness.get_by_role_and_label(Role::ComboBox, "파일 형식").click();
    e.steps(2);
    e.harness.get_by_label("WebVTT(.vtt)").click();
    e.steps(2);
    e.harness.get_by_role_and_label(Role::Button, "확인").click();
    e.steps(3);
    let vtt = std::fs::read_to_string(dir.path().join("시퀀스 01.vtt")).unwrap();
    assert_eq!(vtt, "WEBVTT\n\n1\n00:00:00.000 --> 00:00:03.000\n새 자막\n\n");
    assert_eq!(
        e.asked
            .borrow()
            .iter()
            .map(|(k, x, _)| format!("{k} {x}"))
            .collect::<Vec<_>>(),
        ["EDL edl", "EDL edl", "Avid Log Exchange ale", "자막 vtt"]
    );
}

#[test]
fn timeline_documents_go_out_and_come_back_as_sequences() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("원본 #1.mp4");
    kit::make_clip(
        &kit::tools(),
        &source,
        &ClipSpec {
            frames: 30,
            ..ClipSpec::standard()
        },
    );
    let imports: Rc<RefCell<VecDeque<PathBuf>>> = Rc::new(RefCell::new(VecDeque::from([source.clone()])));
    let asked = Rc::new(RefCell::new(Vec::new()));
    let folder = dir.path().to_path_buf();
    let services = Services {
        pick_import: Box::new({
            let imports = imports.clone();
            move || imports.borrow_mut().pop_front()
        }),
        pick_save_file: Box::new({
            let asked = asked.clone();
            move |kind: &str, ext: &str, name: &str| {
                asked.borrow_mut().push((kind.into(), ext.into(), name.into()));
                Some(folder.join(name))
            }
        }),
        ..common::services()
    };
    let mut harness = common::harness(services);
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
    let started = Instant::now();
    while harness.state().project().duration() != 30 {
        harness.step();
        assert!(started.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut e = Editor { harness, asked };
    let import = |e: &mut Editor, path: PathBuf| {
        imports.borrow_mut().push_back(path);
        e.harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
        e.steps(1);
        let started = Instant::now();
        while e.app().is_importing() {
            e.harness.step();
            assert!(started.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(5));
        }
        e.steps(2);
    };

    for (item, file) in [
        ("OpenTimelineIO…", "시퀀스 01.otio"),
        ("Final Cut Pro XML…", "시퀀스 01.xml"),
        ("FCPXML…", "시퀀스 01.fcpxml"),
    ] {
        e.menu(&["파일", "내보내기", item]);
        e.says(MessageKind::Success, &format!("{file} 내보냄"));
        let sequences = e.app().project().sequences().count();
        import(&mut e, dir.path().join(file));
        e.says(
            MessageKind::Success,
            &format!("‘{file}’을(를) 새 시퀀스로 가져왔습니다."),
        );
        let project = e.app().project();
        assert_eq!(project.sequences().count(), sequences + 1, "{file}");
        assert_eq!(project.assets().len(), 1, "{file}: the clip already in the project");
        let seq = project.sequence().unwrap();
        assert_eq!(seq.id(), project.sequences().last().unwrap().id(), "{file}: opened");
        assert_eq!(project.duration(), 30, "{file}");
        assert_eq!(seq.tracks().map(|t| t.clips().len()).sum::<usize>(), 2, "{file}");
        assert!(!e.app().is_linking_media());
        // 처음 시퀀스로 돌아가 다음 형식을 내보낸다.
        e.harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        e.steps(2);
    }
    assert_eq!(
        e.asked.borrow().iter().map(|(_, x, _)| x.as_str()).collect::<Vec<_>>(),
        ["otio", "xml", "fcpxml"]
    );

    // 디스크에 없는 파일은 문서의 정보로 들어오고 미디어 연결 창이 열린다.
    let gone = dir.path().join("없음.fcpxml");
    std::fs::write(
        &gone,
        r#"<fcpxml version="1.10"><resources><format id="r1" frameDuration="1/30s" width="1280" height="720"/>
<asset id="a" name="사라진.mov" start="0s" duration="10s" hasVideo="1" format="r1"><media-rep src="file:///사라진/사라진.mov"/></asset>
</resources><library><event><project name="옛 편집"><sequence format="r1"><spine>
<asset-clip ref="a" offset="0s" start="0s" duration="2s"/></spine></sequence></project></event></library></fcpxml>"#,
    )
    .unwrap();
    import(&mut e, gone);
    let project = e.app().project();
    assert_eq!(project.assets().len(), 2);
    assert_eq!(project.sequence().unwrap().name, "옛 편집");
    assert_eq!(project.duration(), 60);
    assert!(e.app().is_linking_media(), "asks for the missing file");
    e.harness.key_press(Key::Escape);
    e.steps(2);

    // 읽을 수 없는 문서는 아무것도 바꾸지 않는다.
    let broken = dir.path().join("깨짐.otio");
    std::fs::write(&broken, "{\"OTIO_SCHEMA\": \"Timeline.1\"").unwrap();
    let sequences = e.app().project().sequences().count();
    import(&mut e, broken);
    e.says(MessageKind::Error, "OpenTimelineIO 파일을 읽지 못했습니다");
    assert_eq!(e.app().project().sequences().count(), sequences);
}

#[test]
fn aaf_and_omf_carry_the_sound_and_come_back_as_sequences() {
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
    let imports: Rc<RefCell<VecDeque<PathBuf>>> = Rc::new(RefCell::new(VecDeque::from([source.clone()])));
    let asked = Rc::new(RefCell::new(Vec::new()));
    let folder = dir.path().to_path_buf();
    let services = Services {
        pick_import: Box::new({
            let imports = imports.clone();
            move || imports.borrow_mut().pop_front()
        }),
        pick_save_file: Box::new({
            let asked = asked.clone();
            move |kind: &str, ext: &str, name: &str| {
                asked.borrow_mut().push((kind.into(), ext.into(), name.into()));
                Some(folder.join(name))
            }
        }),
        ..common::services()
    };
    let mut harness = common::harness(services);
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
    let started = Instant::now();
    while harness.state().project().duration() != 30 {
        harness.step();
        assert!(started.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut e = Editor { harness, asked };
    let wait = |e: &mut Editor, busy: fn(&KatarinaApp) -> bool| {
        e.steps(1);
        let started = Instant::now();
        while busy(e.app()) {
            e.harness.step();
            assert!(started.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(5));
        }
        e.steps(2);
    };
    let import = |e: &mut Editor, path: PathBuf| {
        imports.borrow_mut().push_back(path);
        e.harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
        wait(e, KatarinaApp::is_importing);
    };
    let clips = |e: &Editor| -> usize {
        let seq = e.app().project().sequence().unwrap();
        seq.tracks().map(|t| t.clips().len()).sum()
    };

    // AAF: 소리를 채널마다 따로 쓴 파일과 그 파일을 가리키는 문서.
    e.menu(&["파일", "내보내기", "AAF…"]);
    common::check_names(&e.harness);
    e.harness.get_by_label("파일 분리").click();
    e.steps(1);
    e.harness.get_by_label("모노로 분리").click();
    e.steps(1);
    e.harness.get_by_role_and_label(Role::Button, "확인").click();
    wait(&mut e, KatarinaApp::is_exporting_interchange);
    e.says(MessageKind::Success, "시퀀스 01.aaf 내보냄");
    let media = dir.path().join("시퀀스 01 Media");
    let mut written: Vec<String> = std::fs::read_dir(&media)
        .unwrap()
        .map(|f| f.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    written.sort();
    assert_eq!(written, ["원본_A1.wav", "원본_A2.wav"]);
    let sequences = e.app().project().sequences().count();
    import(&mut e, dir.path().join("시퀀스 01.aaf"));
    e.says(MessageKind::Success, "‘시퀀스 01.aaf’을(를) 새 시퀀스로 가져왔습니다.");
    let project = e.app().project();
    assert_eq!(project.sequences().count(), sequences + 1);
    assert_eq!(project.assets().len(), 3, "the movie and one file per channel");
    assert_eq!(project.duration(), 30);
    assert_eq!(clips(&e), 3, "the picture and a mono clip per channel");
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    e.steps(2);

    // 같은 이름의 문서는 덮어쓰지 않는다.
    e.menu(&["파일", "내보내기", "AAF…"]);
    e.harness.get_by_role_and_label(Role::Button, "확인").click();
    e.steps(2);
    e.says(MessageKind::Error, "덮어쓰지 않았습니다");
    assert!(!e.app().is_exporting_interchange());

    // OMF: 소리만, 문서 안에(캡슐화, 핸들 30프레임이지만 원본 끝까지만). 가져오면 문서 옆 폴더에 WAV로 꺼낸다.
    e.menu(&["파일", "내보내기", "OMF…"]);
    e.harness.get_by_role_and_label(Role::Button, "확인").click();
    wait(&mut e, KatarinaApp::is_exporting_interchange);
    e.says(MessageKind::Success, "시퀀스 01.omf 내보냄");
    e.says(MessageKind::Success, "OMF에는 소리만 씁니다");
    import(&mut e, dir.path().join("시퀀스 01.omf"));
    e.says(MessageKind::Success, "‘시퀀스 01.omf’을(를) 새 시퀀스로 가져왔습니다.");
    assert_eq!(clips(&e), 1, "sound only");
    let wav = std::fs::read(dir.path().join("시퀀스 01 오디오").join("원본.wav")).unwrap();
    // 16비트 스테레오 48kHz, 원본 전체(1초).
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 48_000 * 4);
    assert_eq!(
        e.asked
            .borrow()
            .iter()
            .map(|(k, x, _)| format!("{k} {x}"))
            .collect::<Vec<_>>(),
        ["AAF aaf", "AAF aaf", "OMF omf"]
    );
}
