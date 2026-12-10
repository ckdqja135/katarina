//! 시퀀스 ▸ 렌더(FilmCraft와 같다): 효과가 있는 구간은 빨강, 렌더하면 초록이 되고 프로그램 모니터는 렌더 파일을
//! 읽는다(그림은 같다). 렌더 파일은 프로젝트 옆 `Katarina Previews/<이름>/`에 두고, 저장하지 않은 프로젝트의
//! 파일은 처음 저장할 때 그리로 옮긴다. 렌더 파일 삭제는 다시 빨강으로 돌린다.

mod common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use eframe::egui::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::timeline::{BarSpan, BarState};
use katarina_app::{KatarinaApp, MessageKind, Services};
use katarina_core::{EditCommand, FxKind, Project, SeqFrame};
use katarina_media::probe::probe;
use katarina_testkit::{self as kit, ClipSpec};

type Queue = Rc<RefCell<VecDeque<PathBuf>>>;

struct App {
    harness: Harness<'static, KatarinaApp>,
    imports: Queue,
    projects: Queue,
    saves: Queue,
}

impl App {
    fn new() -> Self {
        let (imports, projects, saves): (Queue, Queue, Queue) = Default::default();
        let (i, p, s) = (imports.clone(), projects.clone(), saves.clone());
        let services = Services {
            pick_import: Box::new(move || i.borrow_mut().pop_front()),
            pick_open_project: Box::new(move || p.borrow_mut().pop_front()),
            pick_save_project: Box::new(move |_: &str| s.borrow_mut().pop_front()),
            ..common::services()
        };
        let mut harness = common::harness(services);
        harness.step();
        Self {
            harness,
            imports,
            projects,
            saves,
        }
    }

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

    fn bar(&self) -> Vec<(i64, i64, BarState)> {
        self.app()
            .render_bar()
            .iter()
            .map(|&BarSpan { start, end, state }| (start.0, end.0, state))
            .collect()
    }

    fn message(&self) -> (MessageKind, String) {
        let m = self.app().message().expect("a message");
        (m.kind, m.text.clone())
    }

    /// 눈금자를 눌러 재생 헤드를 옮기고 그 장의 그림(초록 채널)을 받는다.
    fn picture_at(&mut self, frame: i64) -> Vec<u8> {
        let p = self.app().timeline().ruler_point(frame).unwrap();
        self.harness.hover_at(p);
        self.harness.drag_at(p);
        self.harness.drop_at(p);
        self.steps(2);
        assert_eq!(self.app().project().playhead(), SeqFrame(frame));
        self.until(&format!("frame {frame}"), |a| {
            a.player_snapshot()
                .and_then(|s| s.frame.as_ref())
                .is_some_and(|f| f.seq_frame.0 == frame)
        });
        let frame = self.app().player_snapshot().and_then(|s| s.frame.as_ref()).unwrap();
        frame.rgba.as_chunks::<4>().0.iter().map(|p| p[1]).collect()
    }
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// 두 장 사이의 평균 차이(0–255).
fn difference(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(x, y)| f64::from(x.abs_diff(*y))).sum::<f64>() / a.len() as f64
}

#[test]
fn red_segments_render_to_green_and_play_from_their_files() {
    let dir = tempfile::tempdir().unwrap();
    let tools = kit::tools();
    let clip = dir.path().join("클립.mp4");
    kit::make_clip(
        &tools,
        &clip,
        &ClipSpec {
            frames: 60,
            ..ClipSpec::standard()
        },
    );
    // 30프레임에서 나눈 두 클립, 뒤 클립에 가우시안 흐림.
    let mut p = Project::new();
    p.load_media(probe(&tools, &clip).unwrap());
    p.apply(EditCommand::AddEdit { at: SeqFrame(30) }).unwrap();
    let second = p.sequence().unwrap().video_tracks()[0].clips()[1].id;
    p.apply(EditCommand::ApplyFx {
        clips: vec![second],
        kind: FxKind::GaussianBlur,
    })
    .unwrap();
    let file = dir.path().join("영화.katarina");
    std::fs::write(&file, p.to_json()).unwrap();

    let mut app = App::new();
    app.projects.borrow_mut().push_back(file);
    app.menu(&["파일", "프로젝트 열기…"]);
    app.until("the project", |a| a.project().sequence().is_some());
    let folder = dir.path().join("Katarina Previews").join("영화");
    assert_eq!(app.app().render_files_dir(), folder);
    assert_eq!(app.bar(), [(30, 60, BarState::Red)], "the plain clip has no bar");
    let live = app.picture_at(40);

    app.menu(&["시퀀스", "시작~끝 효과 렌더"]);
    app.until("the render", |a| !a.is_rendering());
    assert_eq!(app.message(), (MessageKind::Success, "구간 1개를 렌더했습니다.".into()));
    assert_eq!(app.bar(), [(30, 60, BarState::Green)]);
    let names = files_in(&folder);
    assert_eq!(names.len(), 1);
    assert!(names[0].ends_with(".mov") && names[0].len() == 36, "{names:?}");
    let info = probe(&tools, &folder.join(&names[0])).unwrap();
    let video = info.video.as_ref().unwrap();
    assert_eq!(
        (video.codec.as_str(), video.width, video.height, info.frame_count),
        ("prores", 320, 180, 30)
    );
    assert!(info.audio.is_none());

    // 렌더 파일에서 읽은 그림은 다시 그린 그림과 같다(ProRes라 조금 다르다).
    app.picture_at(10);
    let rendered = app.picture_at(40);
    assert!(difference(&live, &rendered) < 2.0, "{}", difference(&live, &rendered));

    // 빨간 구간이 모두 렌더됐다.
    app.menu(&["시퀀스", "시작~끝 효과 렌더"]);
    assert_eq!(app.message().0, MessageKind::Info);
    assert!(!app.app().is_rendering());

    app.menu(&["시퀀스", "렌더 파일 삭제"]);
    assert_eq!(app.message(), (MessageKind::Info, "렌더 파일 1개를 지웠습니다.".into()));
    assert!(files_in(&folder).is_empty());
    assert_eq!(app.bar(), [(30, 60, BarState::Red)]);
    common::check_names(&app.harness);
}

#[test]
fn an_unsaved_projects_render_files_move_beside_it_on_the_first_save() {
    let dir = tempfile::tempdir().unwrap();
    let tools = kit::tools();
    let clip = dir.path().join("클립.mp4");
    kit::make_clip(
        &tools,
        &clip,
        &ClipSpec {
            frames: 30,
            ..ClipSpec::standard()
        },
    );
    let mut app = App::new();
    app.imports.borrow_mut().push_back(clip);
    app.menu(&["파일", "가져오기…"]);
    app.until("the import", |a| !a.is_importing() && a.project().sequence().is_some());
    // 시퀀스와 같은 크기·프레임 레이트의 클립 하나: 막대가 없다. 시작~끝 렌더는 그래도 렌더한다.
    assert!(app.bar().is_empty());
    let temp = app.app().render_files_dir().to_path_buf();
    assert!(temp.starts_with(std::env::temp_dir()), "{temp:?}");
    app.menu(&["시퀀스", "시작~끝 렌더"]);
    app.until("the render", |a| !a.is_rendering());
    assert_eq!(app.bar(), [(0, 30, BarState::Green)]);
    let names = files_in(&temp);
    assert_eq!(names.len(), 1);

    let file = dir.path().join("새 영화.katarina");
    app.saves.borrow_mut().push_back(file);
    app.menu(&["파일", "저장"]);
    let folder = dir.path().join("Katarina Previews").join("새 영화");
    assert_eq!(app.app().render_files_dir(), folder);
    assert_eq!(files_in(&folder), names);
    assert!(files_in(&temp).is_empty());
    assert_eq!(app.bar(), [(0, 30, BarState::Green)]);
    let _ = std::fs::remove_dir(&temp);
}
