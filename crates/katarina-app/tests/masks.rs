//! 불투명도 마스크·혼합 모드·모션의 기준점을 실제 앱으로: 효과 컨트롤의 마스크 줄, 프로그램 모니터의 마스크
//! 손잡이와 펜, 모션 상자의 기준점(⊕)과 한 축 손잡이.

mod common;

use std::collections::HashSet;
use std::ffi::OsString;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Role, Vec2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::{KatarinaApp, Services};
use katarina_core::mask::{Mask, MaskMode};
use katarina_core::{Blend, Effects};
use katarina_testkit::{self as kit, ClipSpec};

struct Editor {
    harness: Harness<'static, KatarinaApp>,
    _dir: tempfile::TempDir,
    /// 마지막에 버린다(미리보기가 다 그린 뒤 마스크 그림을 지운다).
    _luts: LutFiles,
}

/// 미리보기가 LUT 폴더(임시 폴더의 `katarina-luts`)에 그린 마스크 그림을 시험이 끝나면 지운다(시험 전부터 있던
/// 것은 둔다). 시험들이 같은 폴더를 쓰므로 하나씩 돌린다.
struct LutFiles {
    before: HashSet<OsString>,
    _turn: MutexGuard<'static, ()>,
}

static TURN: Mutex<()> = Mutex::new(());

fn lut_names() -> HashSet<OsString> {
    std::fs::read_dir(std::env::temp_dir().join("katarina-luts"))
        .map(|d| d.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default()
}

impl LutFiles {
    fn new() -> Self {
        let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        Self {
            before: lut_names(),
            _turn: turn,
        }
    }
}

impl Drop for LutFiles {
    fn drop(&mut self) {
        for name in lut_names().difference(&self.before) {
            if name.to_string_lossy().starts_with("mask-") {
                let _ = std::fs::remove_file(std::env::temp_dir().join("katarina-luts").join(name));
            }
        }
    }
}

/// 12초 영상(320×180)을 가져와 V1·A1에 놓고 V1 클립을 고른 편집 화면(효과 컨트롤 패널을 앞에).
fn editor() -> Editor {
    let luts = LutFiles::new();
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("원본.mp4");
    kit::make_clip(&kit::tools(), &source, &ClipSpec::standard());
    let mut queue = Some(source);
    let services = Services {
        pick_import: Box::new(move || queue.take()),
        ..common::services()
    };
    let mut harness = common::harness(services);
    // 효과 컨트롤의 마스크 줄까지 스크롤 없이 보이게 창을 높인다.
    harness.set_size(eframe::egui::vec2(1280.0, 1800.0));
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
    let started = Instant::now();
    while harness.state().project().duration() != 360 {
        harness.step();
        assert!(started.elapsed() < Duration::from_secs(20), "the clip did not load");
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut e = Editor {
        harness,
        _dir: dir,
        _luts: luts,
    };
    e.steps(2);
    let clip = e
        .app()
        .timeline()
        .lane_point(e.app().project().sequence().unwrap(), "V1", 200)
        .unwrap();
    e.click(clip);
    e.harness.get_by_role_and_label(Role::Tab, "효과 컨트롤").click();
    e.steps(2);
    e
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

    fn click(&mut self, p: Pos2) {
        self.click_with(p, Modifiers::NONE);
    }

    /// 수식 키를 누른 채 누른다.
    fn click_with(&mut self, p: Pos2, modifiers: Modifiers) {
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

    fn right_click(&mut self, p: Pos2) {
        let button = |pressed| Event::PointerButton {
            pos: p,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.harness.hover_at(p);
        self.steps(1);
        self.harness.event(button(true));
        self.steps(1);
        self.harness.event(button(false));
        self.steps(3);
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.harness.hover_at(from);
        self.steps(1);
        self.harness.drag_at(from);
        self.steps(1);
        for k in 1..=4 {
            self.harness.hover_at(from + (to - from) * (k as f32 / 4.0));
            self.steps(1);
        }
        self.harness.drop_at(to);
        self.steps(2);
    }

    fn button(&mut self, label: &str) {
        self.harness.get_by_role_and_label(Role::Button, label).click();
        self.steps(2);
    }

    /// 고르기 칸을 열고 항목을 고른다.
    fn choose(&mut self, combo: &str, item: &str) {
        self.harness.get_by_role_and_label(Role::ComboBox, combo).click();
        self.steps(2);
        self.harness.get_by_label(item).click();
        self.steps(2);
    }

    fn labels(&self) -> Vec<&'static str> {
        self.app().project().history().iter().map(|h| h.label).collect()
    }

    fn clip(&self) -> katarina_core::Clip {
        self.app().project().sequence().unwrap().video_tracks()[0].clips()[0].clone()
    }

    fn masks(&self) -> Vec<Mask> {
        self.clip().masks
    }

    fn effects(&self) -> Effects {
        self.clip().effects
    }

    /// 원본(320×180) 픽셀의 프로그램 모니터 화면 자리(모션이 기본일 때).
    fn screen(&self, x: f64, y: f64) -> Pos2 {
        let picture = self.app().program_picture().unwrap();
        picture.min + vec2(x as f32, y as f32) * (picture.width() / 320.0)
    }
}

fn corners(m: &Mask) -> Vec<(i32, i32)> {
    m.path.vertices.iter().map(|v| v.p).collect()
}

#[test]
fn the_mask_block_creates_selects_edits_and_deletes_masks() {
    let mut e = editor();
    // 모션의 새 줄과 불투명도의 혼합 모드.
    for name in ["비율 너비", "기준점 X", "기준점 Y", "깜박임 방지 필터"] {
        e.harness.get_by_role_and_label(Role::SpinButton, name);
    }
    assert!(
        e.harness
            .get_by_role_and_label(Role::SpinButton, "비율 너비")
            .accesskit_node()
            .is_disabled(),
        "scale width is greyed while uniform scale is on"
    );
    e.harness.get_by_role_and_label(Role::CheckBox, "균일 비율").click();
    e.steps(2);
    assert!(!e.effects().uniform_scale);
    assert!(
        !e.harness
            .get_by_role_and_label(Role::SpinButton, "비율 너비")
            .accesskit_node()
            .is_disabled()
    );
    e.choose("혼합 모드", "곱하기");
    assert_eq!(e.effects().blend, Blend::Multiply);
    assert_eq!(e.labels().last(), Some(&"불투명도 변경"));

    // 도구 줄: 타원을 누르면 "마스크 (1)"이 생기고 골라진다.
    let before = e.labels().len();
    e.button("타원 마스크 만들기");
    let masks = e.masks();
    assert_eq!(masks.len(), 1);
    assert_eq!(masks[0].name, "마스크 (1)");
    assert_eq!(masks[0].path.len(), 4);
    let uid = masks[0].uid;
    let clip = e.clip().id;
    assert_eq!(e.app().selected_mask(), Some((clip, uid)));
    assert_eq!(e.labels().len(), before + 1);
    assert_eq!(e.labels().last(), Some(&"마스크 만들기"));
    // 값 줄: 페더 10, 불투명도 100, 확장 0.
    for name in ["마스크 페더", "마스크 불투명도", "마스크 확장"] {
        e.harness
            .get_by_role_and_label(Role::SpinButton, &format!("마스크 (1) {name}"));
    }
    common::check_names(&e.harness);

    // 페더를 끌면 한 단계로 바뀐다.
    let before = e.labels().len();
    let field = e
        .harness
        .get_by_role_and_label(Role::SpinButton, "마스크 (1) 마스크 페더")
        .rect()
        .center();
    e.drag(field, field + vec2(40.0, 0.0));
    assert!(e.masks()[0].feather > 100, "{}", e.masks()[0].feather);
    assert_eq!(e.labels().len(), before + 1);
    assert_eq!(e.labels().last(), Some(&"효과 매개변수 변경"));

    // 모드, 반전됨.
    e.choose("마스크 (1) 마스크 모드", "빼기");
    assert_eq!(e.masks()[0].mode, MaskMode::Subtract);
    e.harness
        .get_by_role_and_label(Role::CheckBox, "마스크 (1) 반전됨")
        .click();
    e.steps(2);
    assert!(e.masks()[0].inverted);
    assert_eq!(e.labels().last(), Some(&"마스크 변경"));

    // 마스크 패스의 시계: 키프레임이 생기고 오른쪽 영역에 보인다.
    e.button("마스크 (1) 마스크 패스 애니메이션 전환");
    assert_eq!(e.masks()[0].path_keys.len(), 1);
    e.harness.get_by_label("마스크 (1) 마스크 패스 키프레임 1");

    // 4점 다각형은 "마스크 (2)". 이름을 누르면 고르고, 다시 누르면 놓는다.
    e.button("4점 다각형 마스크 만들기");
    assert_eq!(e.masks()[1].name, "마스크 (2)");
    assert_eq!(e.masks()[1].path.vertices.iter().filter(|v| v.is_corner()).count(), 4);
    e.harness.get_by_role_and_label(Role::Button, "마스크 (1)").click();
    e.steps(2);
    assert_eq!(e.app().selected_mask(), Some((clip, uid)));
    e.harness.get_by_role_and_label(Role::Button, "마스크 (1)").click();
    e.steps(2);
    assert_eq!(e.app().selected_mask(), None);

    // 이름의 오른쪽 클릭 메뉴로 지우고, 되돌리면 돌아온다.
    let name = e
        .harness
        .get_by_role_and_label(Role::Button, "마스크 (2)")
        .rect()
        .center();
    e.right_click(name);
    e.harness.get_by_label("마스크 삭제").click();
    e.steps(2);
    assert_eq!(e.masks().len(), 1);
    assert_eq!(e.labels().last(), Some(&"마스크 삭제"));
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    e.steps(2);
    assert_eq!(e.masks().len(), 2);
}

#[test]
fn masks_are_moved_and_reshaped_on_the_program_monitor() {
    let mut e = editor();
    e.button("4점 다각형 마스크 만들기");
    // 원본 가운데 (160, 90), 반지름 36: 124–196 × 54–126.
    assert_eq!(
        corners(&e.masks()[0]),
        [(12400, 5400), (19600, 5400), (19600, 12600), (12400, 12600)]
    );
    let per_point = 320.0 / e.app().program_picture().unwrap().width();

    // 페더 손잡이: 맨 위 점(왼쪽 위 모서리)에서 바깥 법선(왼쪽 위) 방향으로 페더/2, 그리고 대 14점. 바깥으로 끌면
    // 페더가 끈 거리의 두 배만큼 커진다.
    let n = vec2(-1.0, -1.0).normalized();
    let h = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    let base = e.screen(124.0 - h, 54.0 - h);
    let handle = base + n * 14.0;
    e.drag(handle, handle + n * 10.0);
    let feather = f64::from(e.masks()[0].feather) / 10.0;
    let want = 10.0 + 2.0 * 10.0 * f64::from(per_point);
    assert!((feather - want).abs() < 1.0, "feather {feather} vs {want}");
    assert_eq!(e.labels().last(), Some(&"마스크 변경"));

    // 안을 끌면 마스크가 옮겨진다(한 번 끈 것은 한 단계).
    let before = e.labels().len();
    let centre = e.screen(160.0, 90.0);
    e.drag(centre, centre + vec2(20.0, 10.0));
    let moved = corners(&e.masks()[0]);
    let dx = moved[0].0 - 12400;
    let dy = moved[0].1 - 5400;
    assert!(
        (f64::from(dx) / 100.0 - 20.0 * f64::from(per_point)).abs() < 1.0,
        "dx {dx}"
    );
    assert!(
        (f64::from(dy) / 100.0 - 10.0 * f64::from(per_point)).abs() < 1.0,
        "dy {dy}"
    );
    assert_eq!(e.labels().len(), before + 1);
    assert_eq!(e.labels().last(), Some(&"마스크 이동"));

    // 꼭짓점 하나를 끌면 그것만 옮겨진다.
    let tl = e.screen(f64::from(moved[0].0) / 100.0, f64::from(moved[0].1) / 100.0);
    e.drag(tl, tl - vec2(10.0, 10.0));
    let after = corners(&e.masks()[0]);
    assert!(
        after[0].0 < moved[0].0 - 500 && after[0].1 < moved[0].1 - 500,
        "{after:?}"
    );
    assert_eq!(after[1..], moved[1..]);
    assert_eq!(e.labels().last(), Some(&"마스크 꼭짓점 이동"));

    // ⌥ 누르기는 모서리를 부드럽게, 그 손잡이가 생긴다.
    let br = e.screen(f64::from(after[2].0) / 100.0, f64::from(after[2].1) / 100.0);
    e.click_with(br, Modifiers::ALT);
    assert!(!e.masks()[0].path.vertices[2].is_corner());
    assert_eq!(e.labels().last(), Some(&"마스크 꼭짓점 변환"));
    // ⌘ 누르기는 꼭짓점을 지운다.
    let tr = e.screen(f64::from(after[1].0) / 100.0, f64::from(after[1].1) / 100.0);
    e.click_with(tr, Modifiers::COMMAND);
    assert_eq!(e.masks()[0].path.len(), 3);
    assert_eq!(e.labels().last(), Some(&"마스크 꼭짓점 삭제"));

    // Esc는 마스크를 놓는다(클립은 골라진 채로).
    assert!(e.app().selected_mask().is_some());
    e.harness.key_press(Key::Escape);
    e.steps(2);
    assert_eq!(e.app().selected_mask(), None);
    assert_eq!(e.app().project().selection().len(), 2);
}

#[test]
fn the_mask_pen_places_points_pulls_handles_and_closes_the_shape() {
    let mut e = editor();
    let clip = e.clip().id;
    e.button("자유 그리기 베지어");
    assert_eq!(e.app().mask_pen(), Some((clip, 0)));
    let points = [(80.0, 40.0), (240.0, 50.0), (230.0, 140.0)];
    for (x, y) in points {
        let p = e.screen(x, y);
        e.click(p);
    }
    assert_eq!(e.app().mask_pen(), Some((clip, 3)));
    // Backspace는 마지막 점을 뺀다. 끌어서 찍으면 손잡이가 생긴다.
    e.harness.key_press(Key::Backspace);
    e.steps(2);
    assert_eq!(e.app().mask_pen(), Some((clip, 2)));
    let p = e.screen(230.0, 140.0);
    e.drag(p, p + vec2(30.0, 0.0));
    let p = e.screen(90.0, 130.0);
    e.click(p);
    assert_eq!(e.app().mask_pen(), Some((clip, 4)));
    // 첫 점을 누르면 닫혀 마스크가 된다(펜은 꺼진다).
    let before = e.labels().len();
    let first = e.screen(80.0, 40.0);
    e.click(first);
    assert_eq!(e.app().mask_pen(), None);
    let masks = e.masks();
    assert_eq!(masks.len(), 1);
    assert_eq!(masks[0].path.len(), 4);
    assert_eq!(e.labels().len(), before + 1);
    assert_eq!(e.labels().last(), Some(&"마스크 만들기"));
    assert!(!masks[0].path.vertices[2].is_corner() && masks[0].path.vertices[0].is_corner());
    assert_eq!(masks[0].path.vertices[0].p, (8000, 4000));
    assert_eq!(e.app().selected_mask(), Some((clip, masks[0].uid)));
    // Esc는 그리던 점을 버린다.
    e.button("자유 그리기 베지어");
    let p = e.screen(100.0, 100.0);
    e.click(p);
    e.harness.key_press(Key::Escape);
    e.steps(2);
    assert_eq!(e.app().mask_pen(), None);
    assert_eq!(e.masks().len(), 1);
}

#[test]
fn the_anchor_point_drags_without_moving_the_picture_and_side_handles_change_one_axis() {
    // 클립을 골라 두어 모션 상자가 이미 그려져 있다.
    let mut e = editor();
    assert!(e.app().motion_box().is_some());
    let picture = e.app().program_picture().unwrap();
    let per_point = 320.0 / f64::from(picture.width());
    // 기준점(⊕)은 화면 가운데. 끌면 기준점과 위치가 함께 옮겨진다.
    let before = e.labels().len();
    let anchor = picture.center();
    e.drag(anchor, anchor + vec2(40.0, 20.0));
    let moved = e.effects();
    let want = (40.0 * per_point * 10.0, 20.0 * per_point * 10.0);
    assert!(
        (f64::from(moved.anchor.0) - want.0).abs() <= 10.0 && (f64::from(moved.anchor.1) - want.1).abs() <= 10.0,
        "{:?}",
        moved.anchor
    );
    let (x, y) = moved.position.unwrap();
    assert!((f64::from(x) - (1600.0 + want.0)).abs() <= 10.0 && (f64::from(y) - (900.0 + want.1)).abs() <= 10.0);
    assert_eq!(e.labels().len(), before + 1);
    assert_eq!(e.labels().last(), Some(&"모션 변경"));

    // 균일 비율을 끄고 오른쪽 가장자리 손잡이를 끌면 비율 너비만 바뀐다.
    e.harness.get_by_role_and_label(Role::CheckBox, "균일 비율").click();
    e.steps(2);
    let right = pos2(picture.right(), picture.center().y);
    let anchor = picture.center() + vec2(40.0, 20.0);
    let to = right + Vec2::new((right.x - anchor.x) * 0.5, 0.0);
    e.drag(right, to);
    let wide = e.effects();
    assert_eq!(wide.scale, 1000);
    assert!((1450..=1550).contains(&wide.scale_width), "{}", wide.scale_width);
}
