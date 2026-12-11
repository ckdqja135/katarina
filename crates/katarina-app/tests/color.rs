//! 색 보정 패널, 비디오 스코프, '색상' 작업 영역을 실제 앱으로: 작업 영역을 바꾸고, 고른 클립에 색 보정을 더해
//! 슬라이더·스위치·곡선·휠·LUT을 바꾸면 프로그램 모니터가 바뀌고, 스코프의 사전 설정을 고른다.

mod common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::dock::{Panel, Workspace, WorkspaceId};
use katarina_app::scopes::ScopeKind;
use katarina_app::{KatarinaApp, Services};
use katarina_core::{Extra, Fx, FxKind, grading as g};
use katarina_testkit::{self as kit, ClipSpec};

struct Editor {
    harness: Harness<'static, KatarinaApp>,
    _dir: tempfile::TempDir,
}

/// 빨강과 파랑을 바꾸는 2³ LUT.
fn swap_lut(path: &std::path::Path) {
    let mut text = String::from("TITLE \"swap\"\nLUT_3D_SIZE 2\n");
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                text.push_str(&format!("{b} {g} {r}\n"));
            }
        }
    }
    std::fs::write(path, text).unwrap();
}

/// 12초 영상을 V1·A1에 놓고 V1 클립을 고른 편집 화면. LUT을 찾으면 빨강·파랑을 바꾸는 LUT을 준다.
fn editor() -> Editor {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("원본.mp4");
    kit::make_clip(&kit::tools(), &source, &ClipSpec::standard());
    let lut: PathBuf = dir.path().join("swap.cube");
    swap_lut(&lut);
    let mut queue = Some(source);
    let services = Services {
        pick_import: Box::new(move || queue.take()),
        pick_lut: Box::new(move || Some(lut.clone())),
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
    let mut e = Editor { harness, _dir: dir };
    e.steps(2);
    let clip = e
        .app()
        .timeline()
        .lane_point(e.app().project().sequence().unwrap(), "V1", 200)
        .unwrap();
    e.click(clip);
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
        for k in 1..=4 {
            self.harness.hover_at(from + (to - from) * (k as f32 / 4.0));
            self.steps(1);
        }
        self.harness.drop_at(to);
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

    /// 창 안 메뉴 막대에서 메뉴를 열고 항목을 고른다(항목 이름 뒤에는 단축키가 붙을 수 있다).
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
    }

    fn tab(&mut self, name: &str) {
        let open = format!("{name}≡");
        self.harness
            .get_all_by_role(Role::Tab)
            .find(|n| n.accesskit_node().label().is_some_and(|l| l == name || l == open))
            .unwrap_or_else(|| panic!("no tab {name:?}"))
            .click();
        self.steps(2);
    }

    fn center(&self, role: Role, label: &str) -> Pos2 {
        self.harness.get_by_role_and_label(role, label).rect().center()
    }

    /// V1 클립의 색 보정.
    fn grading(&self) -> Fx {
        let seq = self.app().project().sequence().unwrap();
        let clip = &seq.video_tracks()[0].clips()[0];
        clip.fx
            .iter()
            .find(|f| f.kind == FxKind::ColorGrading)
            .cloned()
            .expect("the clip has a colour grading")
    }

    fn labels(&self) -> Vec<&'static str> {
        self.app().project().history().iter().map(|h| h.label).collect()
    }

    /// 지금 보이는 미리보기 프레임(R, G, B 평균).
    fn mean(&self) -> [f64; 3] {
        let frame = self.app().player_snapshot().and_then(|s| s.frame.as_ref()).unwrap();
        let mut sum = [0f64; 3];
        for p in frame.rgba.as_chunks::<4>().0 {
            for k in 0..3 {
                sum[k] += f64::from(p[k]);
            }
        }
        let n = (frame.rgba.len() / 4) as f64;
        sum.map(|s| s / n)
    }

    /// 미리보기가 `test`를 만족할 때까지 그린다.
    fn wait_until(&mut self, what: &str, test: impl Fn([f64; 3]) -> bool) -> [f64; 3] {
        let started = Instant::now();
        loop {
            self.harness.step();
            if self.app().player_snapshot().and_then(|s| s.frame.as_ref()).is_some() {
                let mean = self.mean();
                if test(mean) {
                    return mean;
                }
            }
            assert!(started.elapsed() < Duration::from_secs(20), "{what}: {:?}", self.mean());
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
fn the_color_workspace_grades_the_selected_clip_and_shows_scopes() {
    let mut e = editor();
    e.menu(&["창", "작업 영역", "색상"]);
    assert_eq!(e.app().workspace(), WorkspaceId::BuiltIn(Workspace::Color));
    e.steps(2);
    let plain = e.wait_until("first frame", |_| true);

    // 클립에 색 보정을 더한다.
    e.harness
        .get_by_role_and_label(Role::Button, "클립에 색 보정 추가")
        .click();
    e.steps(3);
    assert_eq!(e.labels().last(), Some(&"효과 적용"));
    assert!(e.grading().is_default());

    // 노출 슬라이더를 오른쪽으로 끌면 밝아지고, 끄는 동안의 변경은 한 단계다.
    let steps = e.labels().len();
    let track = e.harness.get_by_role_and_label(Role::Slider, "기본 보정 노출").rect();
    e.drag(track.center(), track.center() + vec2(track.width() * 0.3, 0.0));
    let exposure = e.grading().value(g::EXPOSURE);
    assert!(exposure > 5, "exposure {exposure}");
    assert_eq!(e.labels().len(), steps + 1, "{:?}", e.labels());
    let bright = e.wait_until("brighter", |m| m[1] > plain[1] + 10.0);

    // 두 번 누르면 기본값, 스위치로 섹션을 끄면 그대로 돌아간다.
    common::double_click(&mut e.harness, track.center() + vec2(track.width() * 0.3, 0.0));
    e.steps(2);
    assert_eq!(e.grading().value(g::EXPOSURE), 0);
    e.drag(track.center(), track.center() + vec2(track.width() * 0.3, 0.0));
    e.harness
        .get_by_role_and_label(Role::CheckBox, "기본 보정 켜기/끄기")
        .click();
    e.steps(2);
    assert_eq!(e.grading().value(g::BASIC_ON), 0);
    e.wait_until("basic correction bypassed", |m| (m[1] - plain[1]).abs() < 2.0);
    assert!(bright[1] > plain[1]);
    e.harness
        .get_by_role_and_label(Role::CheckBox, "기본 보정 켜기/끄기")
        .click();
    e.steps(2);

    // 입력 LUT ▸ 찾아보기…: 빨강과 파랑이 바뀐다.
    e.harness
        .get_by_role_and_label(Role::ComboBox, "기본 보정 입력 LUT")
        .click();
    e.steps(2);
    e.harness.get_by_label("찾아보기…").click();
    e.steps(3);
    assert_eq!(e.grading().lut(g::INPUT_LUT).map(|(n, _)| n), Some("swap.cube"));
    assert!(e.labels().last() == Some(&"효과 매개변수 변경"), "{:?}", e.labels());

    // 곡선: 기본 보정을 접고 곡선을 펼쳐 루마 곡선을 끌어 올린다.
    let basic = e.center(Role::Button, "기본 보정");
    e.click(basic);
    let curves = e.center(Role::Button, "곡선");
    e.click(curves);
    let area = e.harness.get_by_role_and_label(Role::Canvas, "곡선 루마 곡선").rect();
    let on_line = area.left_bottom() + vec2(area.width() * 0.25, -area.height() * 0.25);
    e.drag(on_line, on_line - vec2(0.0, area.height() * 0.25));
    match e.grading().extras.get(&g::CURVE_LUMA) {
        Some(Extra::Curve(points)) => {
            assert_eq!(points.len(), 3, "{points:?}");
            assert!(points[2].1 > points[2].0 + 1500, "{points:?}");
        }
        other => panic!("no curve: {other:?}"),
    }

    // 색상 휠: 곡선을 접고, 중간 톤을 오른쪽(빨강)으로 민다.
    let curves = e.center(Role::Button, "곡선");
    e.click(curves);
    let wheels = e.center(Role::Button, "색상 휠 및 일치");
    e.click(wheels);
    let wheel = e.harness.get_by_role_and_label(Role::Canvas, "중간 톤 휠").rect();
    e.click(wheel.center() + vec2(wheel.width() * 0.3, 0.0));
    let (x, y) = e.grading().point(g::WHEEL_MIDTONES);
    assert!(x > 300 && y.abs() < 100, "wheel {x}, {y}");
    // 노출, LUT, 곡선, 휠이 모두 걸린 그림: 밝고 붉다.
    e.wait_until("graded", |m| m[1] > plain[1] + 60.0 && m[0] > m[2] + 8.0);
    common::check_names(&e.harness);

    // 비디오 스코프: 처음에는 퍼레이드, 사전 설정으로 네 개.
    e.tab("비디오 스코프");
    assert_eq!(e.app().scopes().shown, [ScopeKind::Parade]);
    let scopes = e.harness.get_by_role_and_label(Role::Image, "비디오 스코프").rect();
    e.right_click(scopes.center());
    e.menu(&["사전 설정", "4개 스코프(RGB, 8비트)"]);
    assert_eq!(e.app().scopes().shown.len(), 4);
    e.steps(3);
    // 스코프에 무엇인가 그려진다(검은 바탕 위에 밝은 점).
    let image = e.harness.render().expect("render");
    let ppp = image.width() as f32 / 1280.0;
    let lit = (scopes.top() as u32..scopes.bottom() as u32)
        .step_by(2)
        .flat_map(|y| {
            (scopes.left() as u32..scopes.right() as u32)
                .step_by(2)
                .map(move |x| (x, y))
        })
        .filter(|&(x, y)| {
            let p = image.get_pixel((x as f32 * ppp) as u32, (y as f32 * ppp) as u32);
            p[0].max(p[1]).max(p[2]) > 120
        })
        .count();
    assert!(lit > 200, "lit {lit}");
    common::check_names(&e.harness);
    if std::env::var_os("KATARINA_UI_SCREENSHOTS").is_some() {
        let shots = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-screenshots");
        std::fs::create_dir_all(&shots).unwrap();
        image.save(shots.join("color-workspace.png")).unwrap();
    }

    // 편집 작업 영역(⌥⇧1)으로 돌아가면 그 배치가 그대로다.
    e.harness
        .key_press_modifiers(Modifiers::ALT | Modifiers::SHIFT, Key::Num1);
    e.steps(2);
    assert_eq!(e.app().workspace(), WorkspaceId::BuiltIn(Workspace::Editing));
    e.tab("속성");

    // FilmCraft의 다른 작업 영역들: 오디오(⌥⇧5)는 오디오 트랙 믹서와 기본 사운드, 세로는 프로그램 모니터가
    // 오른쪽 전체 높이, 모든 패널은 모든 패널.
    e.harness
        .key_press_modifiers(Modifiers::ALT | Modifiers::SHIFT, Key::Num5);
    e.steps(2);
    assert_eq!(e.app().workspace(), WorkspaceId::BuiltIn(Workspace::Audio));
    let panels = e.app().panels();
    assert!(panels.contains(&Panel::AudioTrackMixer) && panels.contains(&Panel::EssentialSound));
    for (path, workspace) in [
        ("어셈블리", Workspace::Assembly),
        ("효과", Workspace::Effects),
        ("세로", Workspace::Vertical),
        ("모든 패널", Workspace::AllPanels),
    ] {
        e.menu(&["창", "작업 영역", path]);
        e.steps(2);
        assert_eq!(e.app().workspace(), WorkspaceId::BuiltIn(workspace));
    }
    let panels = e.app().panels();
    for panel in [
        Panel::Project,
        Panel::Source,
        Panel::Program,
        Panel::Timeline,
        Panel::ColorGrading,
        Panel::EssentialSound,
        Panel::AudioTrackMixer,
        Panel::VideoScopes,
    ] {
        assert!(panels.contains(&panel), "{panel:?}");
    }
}
