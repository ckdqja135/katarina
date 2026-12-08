//! 자막을 실제 앱으로: 재생 헤드에 추가, 텍스트 패널에서 글 쓰기, 프로그램 모니터에 보이기, 타임라인에서
//! 옮기기·다듬기·지우기, SRT 가져오기, 내보낸 파일에 번인·사이드카.

mod common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers, Pos2, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::{KatarinaApp, Services};
use katarina_core::SeqFrame;
use katarina_export::ExportSettings;
use katarina_testkit::{self as kit, ClipSpec};

struct Editor {
    harness: Harness<'static, KatarinaApp>,
    dir: tempfile::TempDir,
}

/// 12초 영상을 가져온 편집 화면. 다음 가져오기는 `then`(자막 파일 등)을 고른다.
fn editor(then: Option<PathBuf>) -> Editor {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("원본.mp4");
    kit::make_clip(&kit::tools(), &source, &ClipSpec::standard());
    let queue: VecDeque<PathBuf> = std::iter::once(source).chain(then).collect();
    let imports: Rc<RefCell<VecDeque<PathBuf>>> = Rc::new(RefCell::new(queue));
    let services = Services {
        pick_import: Box::new(move || imports.borrow_mut().pop_front()),
        export: ExportSettings {
            preset: "veryfast".into(),
            ..ExportSettings::default()
        },
        export_folder: Some(dir.path().to_path_buf()),
        ..common::services()
    };
    let mut harness = common::harness(services);
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
    let started = Instant::now();
    while harness.state().project().duration() != 360 {
        harness.step();
        assert!(started.elapsed() < Duration::from_secs(20), "the clip did not load");
        std::thread::sleep(Duration::from_millis(5));
    }
    harness.step();
    harness.step();
    Editor { harness, dir }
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

    fn labels(&self) -> Vec<&'static str> {
        self.app().project().history().iter().map(|h| h.label).collect()
    }

    /// 자막: (트랙, 시작, 끝, 글).
    fn captions(&self) -> Vec<(String, i64, i64, String)> {
        let seq = self.app().project().sequence().unwrap();
        seq.caption_tracks()
            .iter()
            .flat_map(|t| {
                t.captions()
                    .iter()
                    .map(|c| (t.name.clone(), c.start.0, c.end().0, c.text.clone()))
            })
            .collect()
    }

    fn ruler(&self, frame: i64) -> Pos2 {
        self.app().timeline().ruler_point(frame).unwrap()
    }

    fn caption_at(&self, frame: i64) -> Pos2 {
        self.app().timeline().caption_point(0, frame).unwrap()
    }

    fn click(&mut self, p: Pos2) {
        self.harness.hover_at(p);
        self.steps(1);
        self.harness.drag_at(p);
        self.steps(1);
        self.harness.drop_at(p);
        self.steps(2);
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.harness.hover_at(from);
        self.steps(1);
        self.harness.drag_at(from);
        self.steps(1);
        self.harness.hover_at(from + (to - from) * 0.5);
        self.steps(1);
        self.harness.hover_at(to);
        self.steps(1);
        self.harness.drop_at(to);
        self.steps(2);
    }

    fn chord(&mut self, modifiers: Modifiers, key: Key) {
        self.harness.key_press_modifiers(modifiers, key);
        self.steps(2);
    }

    fn seek(&mut self, frame: i64) {
        let p = self.ruler(frame);
        self.click(p);
        assert_eq!(self.app().project().playhead(), SeqFrame(frame));
    }

    /// 프로그램 모니터에 `frame`이 보일 때까지 그린다.
    fn wait_for_frame(&mut self, frame: i64) {
        let started = Instant::now();
        while self
            .app()
            .player_snapshot()
            .and_then(|s| s.frame.as_ref())
            .map(|f| f.seq_frame.0)
            != Some(frame)
        {
            self.harness.step();
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "frame {frame} never showed"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        self.steps(2);
    }

    fn until(&mut self, what: &str, done: impl Fn(&KatarinaApp) -> bool) {
        let started = Instant::now();
        while !done(self.app()) {
            self.harness.step();
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "timed out waiting for {what}: {:?}",
                self.app().message()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
fn captions_are_added_written_shown_moved_and_deleted() {
    let mut e = editor(None);
    // ⌘⌥C: 재생 헤드 위치에 3초짜리 자막. 자막 트랙 C1이 타임라인 맨 위에 생긴다.
    e.seek(30);
    e.chord(Modifiers::COMMAND | Modifiers::ALT, Key::C);
    assert_eq!(e.labels().last(), Some(&"자막 추가"));
    assert_eq!(e.captions(), [("C1".to_string(), 30, 120, "새 자막".to_string())]);
    e.harness.get_by_label("C1 트랙 잠금");
    common::check_names(&e.harness);
    // ⌘⌥A: 새 자막 트랙(C2). 되돌려 C1만 남긴다.
    e.chord(Modifiers::COMMAND | Modifiers::ALT, Key::A);
    assert_eq!(e.labels().last(), Some(&"자막 트랙 추가"));
    e.harness.get_by_label("C2 트랙 잠금");
    e.chord(Modifiers::COMMAND, Key::Z);
    assert_eq!(e.app().project().sequence().unwrap().caption_tracks().len(), 1);

    // 텍스트 패널에서 글을 고친다(입력란에서 나오면 한 번의 편집).
    e.harness.get_by_role_and_label(Role::Tab, "텍스트").click();
    e.steps(2);
    // 재생 헤드에 이미 자막이 있으면 자막 추가를 쓸 수 없다.
    let add = e.harness.get_by_label("+ 자막 추가");
    assert!(add.accesskit_node().is_disabled());
    let id = e.app().project().sequence().unwrap().caption_tracks()[0].captions()[0].id;
    let field = format!("자막 글 {}", id.0);
    e.harness.get_by_label(&field).click();
    e.steps(2);
    e.chord(Modifiers::COMMAND, Key::A);
    e.harness.get_by_label(&field).type_text("안녕하세요 카타리나");
    e.steps(1);
    e.harness.key_press(Key::Escape);
    e.steps(2);
    assert_eq!(e.labels().last(), Some(&"자막 텍스트 편집"));
    assert_eq!(e.captions()[0].3, "안녕하세요 카타리나");

    // 프로그램 모니터에 자막이 보인다: C1의 눈을 끄면 화면이 많이 바뀐다.
    e.seek(60);
    e.wait_for_frame(60);
    let shown = e.harness.render().expect("render");
    e.harness.get_by_label("C1 트랙 출력").click();
    e.steps(3);
    let hidden = e.harness.render().expect("render");
    let changed = shown
        .pixels()
        .zip(hidden.pixels())
        .filter(|(a, b)| a.0.iter().zip(b.0.iter()).any(|(x, y)| x.abs_diff(*y) > 40))
        .count();
    assert!(
        changed > 1500,
        "the caption is not drawn on the program monitor ({changed} pixels changed)"
    );
    e.harness.get_by_label("C1 트랙 출력").click();
    e.steps(2);

    // 타임라인: 몸통을 끌면 옮기고, 끝을 끌면 다듬는다.
    let from = e.caption_at(75);
    let to = e.caption_at(105);
    e.drag(from, to);
    assert_eq!(e.labels().last(), Some(&"자막 이동"));
    assert_eq!((e.captions()[0].1, e.captions()[0].2), (60, 150));
    let edge = e.caption_at(150) - eframe::egui::vec2(2.0, 0.0);
    let to = e.caption_at(160) - eframe::egui::vec2(2.0, 0.0);
    e.drag(edge, to);
    assert_eq!(e.labels().last(), Some(&"자막 다듬기"));
    assert_eq!((e.captions()[0].1, e.captions()[0].2), (60, 160));

    // ⌘⌥↓·↑는 다음·이전 자막으로 간다.
    e.harness.key_press(Key::Home);
    e.steps(2);
    e.chord(Modifiers::COMMAND | Modifiers::ALT, Key::ArrowDown);
    assert_eq!(e.app().project().playhead(), SeqFrame(60));

    // 누르면 고르고 Delete로 지운다.
    let body = e.caption_at(100);
    e.click(body);
    assert_eq!(e.app().project().selected_captions(), [id]);
    e.harness.key_press(Key::Delete);
    e.steps(2);
    assert_eq!(e.labels().last(), Some(&"자막 삭제"));
    assert!(e.captions().is_empty());
}

#[test]
fn an_srt_file_is_imported_as_a_caption_track() {
    let dir = tempfile::tempdir().unwrap();
    let srt = dir.path().join("대본.srt");
    std::fs::write(
        &srt,
        "1\n00:00:01,000 --> 00:00:02,000\n첫 자막\n\n2\n00:00:03,000 --> 00:00:04,500\n둘째 자막\n",
    )
    .unwrap();
    let mut e = editor(Some(srt));
    e.chord(Modifiers::COMMAND, Key::I);
    assert_eq!(e.labels().last(), Some(&"자막 가져오기"));
    assert_eq!(
        e.captions(),
        [
            ("C1".to_string(), 30, 60, "첫 자막".to_string()),
            ("C1".to_string(), 90, 135, "둘째 자막".to_string())
        ]
    );
    assert!(e.app().message().is_some_and(|m| m.text.contains("자막 2개")));
}

/// 320×180에서 "새 자막" 칸의 자리(아래 가운데, 아래 여백 8%): x 144..176, y 152..166.
const CAPTION_BOX: (std::ops::Range<usize>, std::ops::Range<usize>) = (144..176, 152..166);

/// 칸 가장자리 둘레(가로, 세로 픽셀): 둘레 픽셀은 플랫폼에 따라 다르게 섞여(Windows CI에서 더 많이 달라졌다) 칸
/// 밖으로 세지 않는다.
const CAPTION_MARGIN: (usize, usize) = (6, 3);

/// 두 영상이 크게 다른 픽셀: 자막 칸 안의 수, 칸 둘레의 수, 그 밖의 수와 그 밖에서 달라진 곳의 범위(x, y).
struct Difference {
    inside: usize,
    near: usize,
    outside: usize,
    outside_span: Option<((usize, usize), (usize, usize))>,
}

fn difference(a: &[u8], b: &[u8]) -> Difference {
    let (xs, ys) = CAPTION_BOX;
    let (mx, my) = CAPTION_MARGIN;
    let (near_xs, near_ys) = (xs.start - mx..xs.end + mx, ys.start - my..ys.end + my);
    let mut d = Difference {
        inside: 0,
        near: 0,
        outside: 0,
        outside_span: None,
    };
    for y in 0..180 {
        for x in 0..320 {
            let i = y * 320 + x;
            if a[i].abs_diff(b[i]) <= 30 {
                continue;
            }
            if xs.contains(&x) && ys.contains(&y) {
                d.inside += 1;
            } else if near_xs.contains(&x) && near_ys.contains(&y) {
                d.near += 1;
            } else {
                d.outside += 1;
                let ((x0, x1), (y0, y1)) = d.outside_span.unwrap_or(((x, x), (y, y)));
                d.outside_span = Some(((x0.min(x), x1.max(x)), (y0.min(y), y1.max(y))));
            }
        }
    }
    d
}

#[test]
fn captions_are_burned_into_the_export_or_written_beside_it() {
    let mut e = editor(None);
    e.seek(30);
    e.chord(Modifiers::COMMAND | Modifiers::ALT, Key::C);
    // ⌘M: 내보내기 화면. 자막 내보내기 옵션의 기본은 번인이다.
    e.chord(Modifiers::COMMAND, Key::M);
    e.harness.get_by_role_and_label(Role::ComboBox, "내보내기 옵션");
    common::check_names(&e.harness);
    e.wait_for_frame(30);
    let burn_preview = e.harness.render().expect("render");
    let output = e.dir.path().join("시퀀스 01.mp4");
    let export = |e: &mut Editor, what: &str| {
        e.harness.get_by_role_and_label(Role::Button, "내보내기").click();
        e.steps(2);
        e.until(what, |app| !app.is_exporting() && app.message().is_some());
        assert!(output.is_file(), "{:?}", e.app().message());
    };
    export(&mut e, "the burned export");
    let burned = kit::decode_gray(&kit::tools(), &output, (320, 180));
    // 버린 영상 폴더에는 번인 그림이 남지 않는다.
    let leftovers: Vec<_> = std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .flatten()
        .filter(|f| {
            f.file_name()
                .to_string_lossy()
                .starts_with(&format!("katarina-captions-{}-", std::process::id()))
        })
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    // 사이드카: 영상에는 자막이 없고 옆에 SRT가 생긴다.
    std::fs::remove_file(&output).unwrap();
    e.harness.get_by_role_and_label(Role::ComboBox, "내보내기 옵션").click();
    e.steps(2);
    e.harness.get_by_label("영상 + 자막 파일 따로").click();
    e.steps(2);
    // 내보내기 화면의 미리보기도 번인할 때만 자막을 보인다.
    let plain_preview = e.harness.render().expect("render");
    // 미리보기는 오른쪽 열 위쪽(1280×820 화면에서 x ≥ 780, y < 400)에 있다.
    let changed = burn_preview
        .enumerate_pixels()
        .filter(|(x, y, _)| *x >= 780 && *y < 400)
        .filter(|(x, y, a)| {
            let b = plain_preview.get_pixel(*x, *y);
            a.0.iter().zip(b.0.iter()).any(|(p, q)| p.abs_diff(*q) > 40)
        })
        .count();
    // 자막 칸(상자와 글자)만큼 바뀐다.
    assert!(
        changed > 300,
        "the export preview does not show the burned caption ({changed})"
    );
    export(&mut e, "the sidecar export");
    assert!(
        e.app().message().unwrap().text.contains("자막 파일 1개"),
        "{:?}",
        e.app().message()
    );
    let srt = std::fs::read_to_string(e.dir.path().join("시퀀스 01.srt")).unwrap();
    assert_eq!(srt, "1\n00:00:01,000 --> 00:00:04,000\n새 자막\n\n");
    let plain = kit::decode_gray(&kit::tools(), &output, (320, 180));

    // 두 영상은 자막이 보이는 30–120프레임의 아래 가운데만 다르다.
    assert_eq!((burned.len(), plain.len()), (360, 360));
    // 칸 안에서는 배경이 어두워지고 흰 글자가 있다.
    let (xs, ys) = CAPTION_BOX;
    for n in [31, 60, 118] {
        let d = difference(&burned[n], &plain[n]);
        assert!(
            d.inside > 300,
            "frame {n}: caption not burned ({} pixels differ)",
            d.inside
        );
        assert!(
            d.outside < 30,
            "frame {n}: the picture changed outside the caption ({} pixels in x, y {:?}; {} near its edge)",
            d.outside,
            d.outside_span,
            d.near
        );
        let frame: &[u8] = &burned[n];
        let white = ys
            .clone()
            .flat_map(|y| xs.clone().map(move |x| frame[y * 320 + x]))
            .filter(|&v| v > 200)
            .count();
        assert!(white > 20, "frame {n}: no white text in the caption ({white})");
    }
    for n in [10, 25, 125, 200] {
        let d = difference(&burned[n], &plain[n]);
        assert!(
            d.inside + d.near + d.outside < 30,
            "frame {n}: caption outside its time ({} + {} + {} pixels)",
            d.inside,
            d.near,
            d.outside
        );
    }
}
