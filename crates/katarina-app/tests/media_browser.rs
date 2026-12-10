//! 창 ▸ 미디어 브라우저(FilmCraft와 같다): 경로로 폴더에 가서 하위 폴더 먼저·이름 순으로 보고(숨김 파일과 가져올 수
//! 없는 파일은 빼고), 고른 파일과 폴더를 파일 ▸ 미디어 브라우저에서 가져오기로 한 번에 가져온다(폴더는 빈으로).
//! 폴더를 두 번 누르면 들어가고 뒤로 돌아오며, 파일을 두 번 누르면 소스 모니터에서 연다(없으면 먼저 가져온다).

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use eframe::egui::{Event, Key, Modifiers, PointerButton, Role, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::{KatarinaApp, MessageKind};
use katarina_testkit::{self as kit, ClipSpec};

struct App {
    harness: Harness<'static, KatarinaApp>,
}

impl App {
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

    fn until(&mut self, what: &str, done: impl Fn(&KatarinaApp) -> bool) {
        let started = Instant::now();
        while !done(self.app()) {
            self.harness.step();
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "timed out waiting for {what}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        self.steps(2);
    }

    /// 목록의 이름들(위에서부터).
    fn rows(&self) -> Vec<String> {
        let mut rows: Vec<(f32, String)> = self
            .harness
            .get_all_by_role(Role::ListItem)
            .filter_map(|n| Some((n.rect().top(), n.accesskit_node().label()?.to_string())))
            .collect();
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        rows.into_iter().map(|r| r.1).collect()
    }

    fn click_row(&mut self, name: &str, modifiers: Modifiers) {
        let rect = self.harness.get_by_role_and_label(Role::ListItem, name).rect();
        let p = pos2(rect.left() + 40.0, rect.center().y);
        self.harness.event(Event::ModifiersChanged(modifiers));
        self.harness.hover_at(p);
        self.steps(1);
        for pressed in [true, false] {
            self.harness.event(Event::PointerButton {
                pos: p,
                button: PointerButton::Primary,
                pressed,
                modifiers,
            });
            self.steps(1);
        }
        self.harness.event(Event::ModifiersChanged(Modifiers::NONE));
        self.steps(2);
    }

    fn go(&mut self, dir: &Path) {
        self.harness.get_by_role_and_label(Role::TextInput, "경로").click();
        self.steps(1);
        self.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
        self.steps(1);
        self.harness
            .get_by_role_and_label(Role::TextInput, "경로")
            .type_text(&dir.to_string_lossy());
        self.steps(1);
        self.harness.key_press(Key::Enter);
        self.steps(3);
    }
}

#[test]
fn browse_import_folders_as_bins_and_open_in_source() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let tools = kit::tools();
    let clip = |path: &Path| {
        kit::make_clip(
            &tools,
            path,
            &ClipSpec {
                frames: 30,
                ..ClipSpec::standard()
            },
        );
    };
    std::fs::create_dir_all(root.join("촬영/보조")).unwrap();
    std::fs::create_dir_all(root.join("빈 폴더")).unwrap();
    clip(&root.join("본편.mp4"));
    clip(&root.join("단독.mp4"));
    clip(&root.join("촬영/a.mp4"));
    clip(&root.join("촬영/보조/b.mp4"));
    std::fs::write(root.join("메모.txt"), "x").unwrap();
    std::fs::write(root.join(".숨김.mp4"), "x").unwrap();

    let mut e = App {
        harness: common::harness(common::services()),
    };
    e.steps(1);
    e.menu(&["창", "미디어 브라우저"]);
    common::check_names(&e.harness);
    e.go(&root);
    assert_eq!(e.app().media_browser_dir(), Some(root.as_path()));
    assert_eq!(e.rows(), ["빈 폴더", "촬영", "단독.mp4", "본편.mp4"]);

    // 파일 하나와 폴더 하나를 골라 한 번에 가져온다: 폴더는 빈으로, 시퀀스는 영상이 있는 첫 파일로.
    e.click_row("본편.mp4", Modifiers::NONE);
    e.click_row("촬영", Modifiers::COMMAND);
    assert_eq!(e.app().media_browser_selection().len(), 2);
    e.menu(&["파일", "미디어 브라우저에서 가져오기"]);
    e.until("the import", |app| app.project().assets().len() == 3);
    let p = e.app().project();
    let names: Vec<String> = p
        .assets()
        .iter()
        .map(|a| a.info.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["본편.mp4", "a.mp4", "b.mp4"]);
    let bins: Vec<&str> = p.bins().iter().map(|b| b.name.as_str()).collect();
    assert_eq!(bins, ["촬영", "보조"]);
    assert_eq!(p.bin_of(p.assets()[2].id), Some(p.bins()[1].id));
    assert_eq!(p.bin_of(p.bins()[1].id), Some(p.bins()[0].id));
    assert!(p.sequence().is_some());
    assert_eq!(e.app().message().map(|m| m.kind), Some(MessageKind::Success));

    // 미디어가 없는 폴더는 가져오지 않고 알린다.
    e.click_row("빈 폴더", Modifiers::NONE);
    e.menu(&["파일", "미디어 브라우저에서 가져오기"]);
    e.until("the empty import", |app| {
        app.message().is_some_and(|m| m.kind == MessageKind::Error)
    });
    assert!(e.app().message().unwrap().text.contains("가져올 미디어가 없습니다"));
    assert_eq!(e.app().project().assets().len(), 3);

    // 폴더를 두 번 누르면 들어가고, 뒤로 돌아온다.
    common::double_click_item(&mut e.harness, "촬영");
    assert_eq!(e.app().media_browser_dir(), Some(root.join("촬영").as_path()));
    assert_eq!(e.rows(), ["보조", "a.mp4"]);
    // 이미 가져온 파일은 그 항목을 소스 모니터에서 연다.
    common::double_click_item(&mut e.harness, "a.mp4");
    let a = e.app().project().assets()[1].id;
    assert_eq!(e.app().source_monitor().map(|s| s.0), Some(a));
    assert_eq!(e.app().project().assets().len(), 3);
    e.harness.get_by_role_and_label(Role::Button, "뒤로").click();
    e.steps(3);
    assert_eq!(e.app().media_browser_dir(), Some(root.as_path()));

    // 프로젝트에 없는 파일은 가져와서 연다.
    common::double_click_item(&mut e.harness, "단독.mp4");
    e.until("the open in source", |app| app.project().assets().len() == 4);
    let solo = e.app().project().assets()[3].id;
    assert_eq!(e.app().source_monitor().map(|s| s.0), Some(solo));
}
