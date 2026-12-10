//! 클립 ▸ 프록시(FilmCraft와 같다): 고른 동영상의 프록시를 원본 옆 `Proxies` 폴더에 만들어 한 번의 편집으로 붙이고,
//! 길이·프레임 레이트가 다른 파일은 연결하지 않는다. 떼고, 취소하면 다 만든 것만 붙고, 보기 ▸ 프록시 전환은 설정에 남는다.

mod common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use eframe::egui::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::{KatarinaApp, MessageKind, Services};
use katarina_media::probe::probe;
use katarina_testkit::{self as kit, ClipSpec};

struct App {
    harness: Harness<'static, KatarinaApp>,
    imports: Rc<RefCell<VecDeque<PathBuf>>>,
}

impl App {
    fn new() -> Self {
        let imports: Rc<RefCell<VecDeque<PathBuf>>> = Rc::default();
        let i = imports.clone();
        let services = Services {
            pick_import: Box::new(move || i.borrow_mut().pop_front()),
            ..common::services()
        };
        let mut harness = common::harness(services);
        harness.step();
        Self { harness, imports }
    }

    fn app(&self) -> &KatarinaApp {
        self.harness.state()
    }

    fn steps(&mut self, n: usize) {
        for _ in 0..n {
            self.harness.step();
        }
    }

    /// 메뉴 단추를 차례로 누른다(이름 뒤에 단축키가 붙을 수 있다).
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
        self.harness.get_by_role_and_label(Role::Button, label).click();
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

    fn proxy(&self) -> Option<PathBuf> {
        self.app().project().assets()[0].proxy.clone()
    }

    fn message(&self) -> (MessageKind, String) {
        let message = self.app().message().expect("a message");
        (message.kind, message.text.clone())
    }
}

#[test]
fn proxies_are_made_beside_the_media_checked_detached_and_switched() {
    let dir = tempfile::tempdir().unwrap();
    let tools = kit::tools();
    let sea = dir.path().join("바다.mp4");
    kit::make_clip(
        &tools,
        &sea,
        &ClipSpec {
            frames: 60,
            ..ClipSpec::standard()
        },
    );
    let short = dir.path().join("짧은.mp4");
    kit::make_clip(
        &tools,
        &short,
        &ClipSpec {
            frames: 30,
            audio: None,
            ..ClipSpec::standard()
        },
    );
    let mut app = App::new();
    app.imports.borrow_mut().push_back(sea.clone());
    app.menu(&["파일", "가져오기…"]);
    app.until("the import", |a| !a.is_importing() && !a.project().assets().is_empty());
    assert_eq!(app.app().project().assets()[0].info.path, sea);

    // 프로젝트 패널에서 고르고 만든다: ¼ 크기 ProRes 422 Proxy, 소리 없이, 원본 옆 Proxies 폴더에.
    app.harness.get_by_role_and_label(Role::ListItem, "바다.mp4").click();
    app.steps(2);
    app.menu(&["클립", "프록시", "프록시 만들기…"]);
    app.harness.get_by_label("클립 1개 선택됨.");
    app.click("확인");
    app.until("the proxy", |a| !a.is_making_proxies());
    let made = dir.path().join("Proxies").join("바다_Proxy.mov");
    assert_eq!(app.proxy(), Some(made.clone()), "{:?}", app.message());
    assert_eq!(
        app.message(),
        (MessageKind::Success, "프록시 1개를 만들어 연결했습니다.".into())
    );
    assert_eq!(app.app().project().history().last().unwrap().label, "프록시 연결");
    let info = probe(&tools, &made).unwrap();
    let video = info.video.as_ref().unwrap();
    assert_eq!((video.codec.as_str(), video.width, video.height), ("prores", 80, 44));
    assert!(info.audio.is_none());
    assert_eq!(
        (info.frame_rate, info.frame_count),
        (app.app().project().assets()[0].info.frame_rate, 60)
    );

    // 떼기.
    app.menu(&["클립", "프록시", "프록시 분리"]);
    assert_eq!(app.proxy(), None);
    assert_eq!(app.app().project().history().last().unwrap().label, "프록시 분리");

    // 연결…: 길이가 다른 파일은 붙이지 않고, 맞는 파일은 붙인다.
    app.imports.borrow_mut().push_back(short);
    app.menu(&["클립", "프록시", "프록시 연결…"]);
    app.until("the check", |a| !a.is_importing());
    let (kind, text) = app.message();
    assert_eq!(kind, MessageKind::Error);
    assert!(text.contains("프록시 길이"), "{text}");
    assert_eq!(app.proxy(), None);
    app.imports.borrow_mut().push_back(made.clone());
    app.menu(&["클립", "프록시", "프록시 연결…"]);
    app.until("the attach", |a| {
        !a.is_importing() && a.project().assets()[0].proxy.is_some()
    });
    assert_eq!(app.proxy(), Some(made.clone()));

    // 다시 만들다 취소하면 다 만든 것만 붙고, 쓰다 만 파일은 남지 않는다.
    app.menu(&["클립", "프록시", "프록시 만들기…"]);
    app.click("확인");
    assert!(app.app().is_making_proxies());
    app.click("프록시 만들기 취소");
    app.until("the cancel", |a| !a.is_making_proxies());
    let (kind, text) = app.message();
    assert_eq!(kind, MessageKind::Info);
    assert!(text.starts_with("프록시 만들기를 취소했습니다."), "{text}");
    let second = dir.path().join("Proxies").join("바다_Proxy 2.mov");
    let left: Vec<PathBuf> = std::fs::read_dir(dir.path().join("Proxies"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert!(left.iter().all(|p| *p == made || *p == second), "{left:?}");
    let expected = if second.exists() { second } else { made };
    assert_eq!(app.proxy(), Some(expected));

    // 프록시 전환은 설정에 남는다.
    assert!(!app.app().uses_proxies());
    app.menu(&["보기", "프록시 전환"]);
    assert!(app.app().uses_proxies());
    common::check_names(&app.harness);
}
