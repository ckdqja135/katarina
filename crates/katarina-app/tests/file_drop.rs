//! 파일 탐색기에서 끌어 온 파일: 빈 프로젝트에 놓으면 가져와 시퀀스를 만들고, 타임라인에 놓으면 그 자리부터 이어
//! 놓으며, 다른 곳에 놓으면 프로젝트에만 가져온다. 가져올 수 없는 파일은 알린다.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Pos2, pos2};
use egui_kittest::Harness;
use katarina_app::{KatarinaApp, MessageKind};
use katarina_core::SeqFrame;
use katarina_testkit::{self as kit, ClipSpec};

#[derive(Debug)]
struct File(PathBuf);

impl egui::DroppedFile for File {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        Err("the app reads the path".into())
    }
}

/// `files`를 `p` 위로 끌어 왔다가 놓는다.
fn drop_files(harness: &mut Harness<'static, KatarinaApp>, p: Pos2, files: &[&PathBuf]) {
    harness.input_mut().hovered_files = files
        .iter()
        .map(|f| egui::HoveredFile {
            path: Some(f.to_path_buf()),
            ..Default::default()
        })
        .collect();
    harness.hover_at(p);
    harness.step();
    harness.step();
    if std::env::var_os("KATARINA_UI_SCREENSHOTS").is_some() {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-screenshots");
        std::fs::create_dir_all(&dir).unwrap();
        let name = format!("file-drop-{}.png", harness.state().project().assets().len());
        harness.render().unwrap().save(dir.join(name)).unwrap();
    }
    harness.input_mut().hovered_files.clear();
    for f in files {
        harness.input_mut().dropped_files.push(Arc::new(File(f.to_path_buf())));
    }
    harness.step();
}

fn until(harness: &mut Harness<'static, KatarinaApp>, what: &str, done: impl Fn(&KatarinaApp) -> bool) {
    let started = Instant::now();
    while !done(harness.state()) {
        harness.step();
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    harness.step();
    harness.step();
}

/// V1의 클립들: (시작, 길이).
fn v1(app: &KatarinaApp) -> Vec<(i64, i64)> {
    app.project().sequence().unwrap().video_tracks()[0]
        .clips()
        .iter()
        .map(|c| (c.start.0, c.frames))
        .collect()
}

#[test]
fn files_from_the_desktop_land_on_the_timeline_or_in_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let clip = |name: &str, frames| {
        let path = dir.path().join(name);
        let spec = ClipSpec {
            frames,
            ..ClipSpec::standard()
        };
        kit::make_clip(&kit::tools(), &path, &spec);
        path
    };
    let (long, a, b) = (clip("long.mp4", 120), clip("a.mp4", 30), clip("b.mp4", 20));
    let note = dir.path().join("메모.txt");
    std::fs::write(&note, "x").unwrap();
    let mut h = common::harness(common::services());
    h.step();
    common::check_names(&h);

    // 빈 프로젝트: 시퀀스가 생긴다.
    drop_files(&mut h, pos2(640.0, 300.0), &[&long]);
    until(&mut h, "the first import", |app| app.project().duration() == 120);
    assert_eq!(v1(h.state()), [(0, 120)]);

    // 타임라인의 빈 자리에 둘: 그 자리부터 이어 놓고, 놓은 것을 고른다.
    let point = |h: &Harness<'static, KatarinaApp>, at| {
        let app = h.state();
        app.timeline()
            .lane_point(app.project().sequence().unwrap(), "V1", at)
            .unwrap()
    };
    // 첫 클립의 끝 가까이라 거기에 붙는다.
    let p = point(&h, 121);
    drop_files(&mut h, p, &[&a, &b]);
    until(&mut h, "the drop on the timeline", |app| v1(app).len() == 3);
    assert_eq!(v1(h.state()), [(0, 120), (120, 30), (150, 20)]);
    assert_eq!(h.state().project().playhead(), SeqFrame(0));

    // 다른 곳에 놓으면 프로젝트에만. 가져올 수 없는 파일은 알린다.
    drop_files(&mut h, pos2(640.0, 200.0), &[&a, &note]);
    until(&mut h, "the drop on the project", |app| {
        app.project().assets().len() == 4
    });
    assert_eq!(v1(h.state()).len(), 3);
    let message = h.state().message().unwrap();
    assert!(message.text.contains("메모.txt"), "{}", message.text);

    drop_files(&mut h, pos2(640.0, 200.0), &[&note]);
    until(&mut h, "the refusal", |app| {
        app.message().is_some_and(|m| m.kind == MessageKind::Error)
    });
    assert_eq!(h.state().project().assets().len(), 4);
}
