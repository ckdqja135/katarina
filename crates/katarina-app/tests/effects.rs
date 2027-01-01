//! 효과 컨트롤의 모션·불투명도·볼륨을 실제 앱으로: 값을 끌면 프로그램 모니터가 바뀌고 작업 내역에는
//! 한 단계로 남으며, ↺로 되돌리고, 실행 취소된다.

mod common;

use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers, Pos2, Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::{KatarinaApp, Services};
use katarina_core::keyframe::Interp;
use katarina_core::{Effects, SeqFrame};
use katarina_testkit::{self as kit, ClipSpec};

struct Editor {
    harness: Harness<'static, KatarinaApp>,
    _dir: tempfile::TempDir,
}

/// 12초 영상을 가져와 V1·A1에 놓고 V1 클립을 고른 편집 화면(효과 컨트롤 패널을 앞에).
fn editor() -> Editor {
    editor_with(|services| services)
}

/// [`editor`]와 같고, 서비스를 더 바꾼다.
fn editor_with(change: impl FnOnce(Services) -> Services) -> Editor {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("원본.mp4");
    kit::make_clip(&kit::tools(), &source, &ClipSpec::standard());
    let mut queue = Some(source);
    let services = change(Services {
        pick_import: Box::new(move || queue.take()),
        ..common::services()
    });
    let mut harness = common::harness(services);
    // 모션·불투명도의 줄(기준점, 혼합 모드, 마스크 도구)까지 있어 볼륨과 효과 줄이 보이게 창을 높인다.
    harness.set_size(eframe::egui::vec2(1280.0, 1100.0));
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
        self.harness.hover_at(p);
        self.steps(1);
        self.harness.drag_at(p);
        self.steps(1);
        self.harness.drop_at(p);
        self.steps(2);
    }

    /// ⌘를 누른 채 `p`를 누른다.
    fn command_click(&mut self, p: Pos2) {
        use eframe::egui::{Event, PointerButton};
        self.harness.event(Event::ModifiersChanged(Modifiers::COMMAND));
        self.harness.hover_at(p);
        self.steps(1);
        for pressed in [true, false] {
            self.harness.event(Event::PointerButton {
                pos: p,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::COMMAND,
            });
            self.steps(1);
        }
        self.harness.event(Event::ModifiersChanged(Modifiers::NONE));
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

    /// 보조 키를 누른 채 끈다.
    fn drag_with(&mut self, modifiers: Modifiers, from: Pos2, to: Pos2) {
        use eframe::egui::{Event, PointerButton};
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers,
        };
        self.harness.event(Event::ModifiersChanged(modifiers));
        self.harness.hover_at(from);
        self.steps(1);
        self.harness.event(button(from, true));
        self.steps(1);
        for k in 1..=4 {
            self.harness.hover_at(from + (to - from) * (k as f32 / 4.0));
            self.steps(1);
        }
        self.harness.event(button(to, false));
        self.steps(1);
        self.harness.event(Event::ModifiersChanged(Modifiers::NONE));
        self.steps(2);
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

    /// 효과 컨트롤은 패널보다 길 수 있다(시간 다시 매기기 아래의 효과, 소리): 누르기 전에 보이게 굴린다.
    /// 굴리기는 몇 프레임 뒤에 자리를 잡는다.
    fn show(&mut self, role: Role, label: &str) {
        self.harness.get_by_role_and_label(role, label).scroll_to_me();
        self.steps(5);
    }

    /// 숫자 칸을 눌러 값을 새로 쓴다.
    fn type_number(&mut self, label: &str, text: &str) {
        self.show(Role::SpinButton, label);
        self.harness.get_by_role_and_label(Role::SpinButton, label).click();
        self.steps(2);
        self.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
        self.steps(1);
        self.harness
            .get_by_role_and_label(Role::SpinButton, label)
            .type_text(text);
        self.steps(2);
    }

    /// 눈금자를 눌러 재생 헤드를 `frame`으로 옮긴다.
    fn seek(&mut self, frame: i64) {
        let p = self.app().timeline().ruler_point(frame).unwrap();
        self.click(p);
        assert_eq!(self.app().project().playhead(), SeqFrame(frame));
    }

    fn labels(&self) -> Vec<&'static str> {
        self.app().project().history().iter().map(|h| h.label).collect()
    }

    /// (V1 클립, A1 클립)의 효과.
    fn effects(&self) -> (Effects, Effects) {
        let seq = self.app().project().sequence().unwrap();
        (
            seq.video_tracks()[0].clips()[0].effects,
            seq.audio_tracks()[0].clips()[0].effects,
        )
    }

    /// 이름이 `label`인 숫자를 오른쪽으로 `dx`점 끈다(여러 번에 나눠 움직인다).
    fn drag_number(&mut self, label: &str, dx: f32) {
        self.show(Role::SpinButton, label);
        let from = self
            .harness
            .get_by_role_and_label(Role::SpinButton, label)
            .rect()
            .center();
        self.harness.hover_at(from);
        self.steps(1);
        self.harness.drag_at(from);
        self.steps(1);
        for k in 1..=4 {
            self.harness.hover_at(from + vec2(dx * k as f32 / 4.0, 0.0));
            self.steps(1);
        }
        self.harness.drop_at(from + vec2(dx, 0.0));
        self.steps(2);
    }

    /// 프로그램 모니터에 `frame`이 보일 때까지 그린다.
    fn wait_for_frame(&mut self, frame: i64) {
        let started = Instant::now();
        loop {
            let shown = self
                .app()
                .player_snapshot()
                .and_then(|s| s.frame.as_ref())
                .map(|f| f.seq_frame.0);
            if shown == Some(frame) {
                break;
            }
            self.harness.step();
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "frame {frame} never showed"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        self.steps(2);
    }

    /// 지금 보이는 미리보기 프레임의 밝기 합(그림이 바뀌었는지 보기 위해).
    fn picture(&self) -> Vec<u8> {
        let frame = self.app().player_snapshot().and_then(|s| s.frame.as_ref()).unwrap();
        frame.rgba.as_chunks::<4>().0.iter().map(|p| p[1]).collect()
    }
}

#[test]
fn effect_controls_change_the_picture_and_the_sound_in_one_step_each() {
    let mut e = editor();
    for name in ["위치 X", "위치 Y", "비율", "회전", "불투명도", "레벨"] {
        e.harness.get_by_role_and_label(Role::SpinButton, name);
    }
    e.harness.get_by_role_and_label(Role::Button, "모션 재설정");
    common::check_names(&e.harness);
    let before = e.labels().len();
    e.wait_for_frame(0);
    let full = e.picture();

    // 비율을 왼쪽으로 끌면 줄어들고, 끄는 동안의 변경은 작업 내역 한 단계다.
    e.drag_number("비율", -120.0);
    let (video, _) = e.effects();
    assert!(video.scale < 800, "scale {}", video.scale);
    assert_eq!(e.labels().len(), before + 1, "{:?}", e.labels());
    assert_eq!(e.labels().last(), Some(&"모션 변경"));
    // 프로그램 모니터의 그림이 바뀐다(작아진 그림 둘레에 검은 바탕).
    let started = Instant::now();
    let changed = loop {
        e.steps(1);
        let now = e.picture();
        let changed = now.iter().zip(&full).filter(|(a, b)| a.abs_diff(**b) > 30).count();
        if changed > now.len() / 10 || started.elapsed() > Duration::from_secs(10) {
            break changed;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(
        changed > full.len() / 10,
        "the program monitor did not change ({changed})"
    );

    // 두 번째 끌기는 새 단계다.
    e.drag_number("회전", 60.0);
    assert!(e.effects().0.rotation > 0);
    assert_eq!(e.labels().len(), before + 2);

    // ↺: 모션을 기본값으로.
    e.harness.get_by_role_and_label(Role::Button, "모션 재설정").click();
    e.steps(2);
    assert_eq!(e.labels().last(), Some(&"효과 재설정"));
    assert_eq!(e.effects().0, Effects::default());

    // 소리: 레벨을 왼쪽으로 끌면 줄어든다(연결된 소리 클립).
    e.drag_number("레벨", -80.0);
    let (_, audio) = e.effects();
    assert!(audio.volume < 0, "volume {}", audio.volume);
    assert_eq!(e.labels().last(), Some(&"볼륨 변경"));

    // 실행 취소는 한 단계씩.
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    e.steps(2);
    assert_eq!(e.effects().1, Effects::default());
    assert_eq!(e.app().project().playhead(), SeqFrame(0));
}

#[test]
fn the_motion_box_on_the_program_monitor_moves_scales_and_turns_the_clip() {
    let mut e = editor();
    let clip = e.app().project().sequence().unwrap().video_tracks()[0].clips()[0].id;
    // 클립을 고르면 프로그램 모니터에 상자가 그려지고, 효과 컨트롤의 "모션"을 누르면 놓고 다시 누르면 그린다.
    assert_eq!(e.app().motion_box(), Some(clip));
    e.harness.get_by_label("모션").click();
    e.steps(2);
    assert_eq!(e.app().motion_box(), None);
    e.harness.get_by_label("모션").click();
    e.steps(2);
    assert_eq!(e.app().motion_box(), Some(clip));
    let picture = e.app().program_picture().unwrap();
    let per_point = 320.0 / picture.width();
    let before = e.labels().len();

    // 안을 끌면 옮긴다(한 번 끈 것은 작업 내역 한 단계). 가운데는 기준점(⊕)이라 비켜서 누른다.
    let start = picture.center() + vec2(30.0, 25.0);
    e.drag(start, start + vec2(40.0, -20.0));
    let moved = e.effects().0;
    let (x, y) = moved.position.unwrap();
    assert!(
        (f64::from(x) / 10.0 - (160.0 + 40.0 * f64::from(per_point))).abs() < 1.0,
        "x {x}"
    );
    assert!(
        (f64::from(y) / 10.0 - (90.0 - 20.0 * f64::from(per_point))).abs() < 1.0,
        "y {y}"
    );
    assert_eq!(e.labels().len(), before + 1);
    assert_eq!(e.labels().last(), Some(&"모션 변경"));

    // 왼쪽 아래 모서리(오른쪽 위로 옮겨 화면 안에 있다)를 가운데 쪽으로 반 끌면 반 크기가 된다.
    let centre = picture.center() + vec2(40.0, -20.0);
    let corner = centre + vec2(-picture.width(), picture.height()) / 2.0;
    e.drag(corner, centre + (corner - centre) * 0.5);
    let scale = e.effects().0.scale;
    assert!((480..=520).contains(&scale), "scale {scale}");

    // 상자 바로 위 바깥에서 오른쪽으로 끌면 시계 방향으로 돈다.
    let top = centre - vec2(0.0, picture.height() / 4.0 + 12.0);
    e.drag(top, top + vec2(60.0, 0.0));
    assert!(e.effects().0.rotation > 0, "rotation {}", e.effects().0.rotation);
    assert_eq!(e.labels().len(), before + 3);

    // 상자 옆을 누르면 놓는다. 화면을 두 번 누르면 그 자리의 클립에 다시 그린다.
    let beside = centre - vec2(picture.width() / 4.0 + 40.0, 0.0);
    e.click(beside);
    assert_eq!(e.app().motion_box(), None);
    common::double_click(&mut e.harness, centre);
    assert_eq!(e.app().motion_box(), Some(clip));
}

#[test]
fn the_part_outside_the_frame_is_shown_dimly_while_the_motion_box_is_up() {
    let mut e = editor();
    e.wait_for_frame(0);
    let picture = e.app().program_picture().unwrap();
    // 화면 바로 위의 띠(밖으로 나간 그림이 보일 자리)의 평균 밝기.
    let above = |e: &mut Editor| -> f64 {
        let image = e.harness.render().unwrap();
        let (x0, x1) = (picture.left() as u32 + 60, picture.right() as u32 - 60);
        let (y0, y1) = (picture.top() as u32 - 12, picture.top() as u32 - 4);
        let (mut sum, mut n) = (0.0, 0.0);
        for y in y0..y1 {
            for x in x0..x1 {
                let p = image.get_pixel(x, y);
                sum += f64::from(p[0]) + f64::from(p[1]) + f64::from(p[2]);
                n += 3.0;
            }
        }
        sum / n
    };
    let empty = above(&mut e);

    // 위로 나가게 키우면 잘리는 부분이 흐리게 보인다(원본 장을 읽을 때까지 기다린다).
    e.type_number("비율", "150");
    let started = Instant::now();
    while above(&mut e) < empty + 15.0 {
        e.steps(1);
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "nothing shows outside the frame ({} from {empty})",
            above(&mut e)
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    // 손잡이를 끄는 동안의 화면(크기 표시).
    if std::env::var_os("KATARINA_UI_SCREENSHOTS").is_some() {
        // 위 가장자리 손잡이.
        let top = picture.center_top() - vec2(0.0, picture.height() * 0.25);
        e.harness.hover_at(top);
        e.steps(1);
        e.harness.drag_at(top);
        e.steps(1);
        e.harness.hover_at(top + vec2(0.0, 10.0));
        e.steps(3);
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-screenshots");
        std::fs::create_dir_all(&dir).unwrap();
        e.harness.render().unwrap().save(dir.join("beyond.png")).unwrap();
        e.harness.drop_at(top);
        e.steps(2);
    }

    // 상자를 놓으면 사라진다.
    e.harness.get_by_label("모션").click();
    e.steps(2);
    assert_eq!(e.app().motion_box(), None);
    assert!((above(&mut e) - empty).abs() < 3.0);
}

#[test]
fn keyframes_are_set_navigated_and_removed_from_effect_controls() {
    let mut e = editor();
    let clip = e.app().project().sequence().unwrap().video_tracks()[0].clips()[0].id;
    let keys = |e: &Editor| -> Vec<i64> {
        let seq = e.app().project().sequence().unwrap();
        let c = seq.clip(clip).unwrap().1;
        c.keyframes
            .scale
            .iter()
            .map(|k| c.key_frame(k.at, seq.frame_rate()).0)
            .collect()
    };
    let scale_at = |e: &Editor, at: i64| {
        let seq = e.app().project().sequence().unwrap();
        seq.clip(clip)
            .unwrap()
            .1
            .effects_at(SeqFrame(at), seq.frame_rate())
            .scale
    };
    let button = |e: &mut Editor, name: &str| {
        e.harness.get_by_role_and_label(Role::Button, name).click();
        e.steps(2);
    };
    // 시계를 켜면 재생 헤드(0)에 첫 키프레임이 생기고 ◀ ◆ ▶가 나타난다.
    assert!(e.harness.query_by_label("비율 키프레임 추가/제거").is_none());
    button(&mut e, "비율 애니메이션 전환");
    assert_eq!(e.labels().last(), Some(&"애니메이션 전환"));
    assert_eq!(keys(&e), [0]);
    common::check_names(&e.harness);
    e.wait_for_frame(0);
    let big = e.picture();

    // 90으로 가서 비율을 줄이면 그 자리에 두 번째 키프레임.
    e.seek(90);
    e.drag_number("비율", -100.0);
    assert_eq!(keys(&e), [0, 90]);
    assert_eq!(e.labels().last(), Some(&"모션 변경"));
    let small = scale_at(&e, 90);
    assert!(small < 900, "{small}");
    assert_eq!(scale_at(&e, 45), (1000 + small) / 2);
    // 프로그램 모니터: 90의 화면은 0의 화면보다 작다(둘레가 검다).
    e.wait_for_frame(90);
    let changed = e
        .picture()
        .iter()
        .zip(&big)
        .filter(|(a, b)| a.abs_diff(**b) > 30)
        .count();
    assert!(
        changed > big.len() / 20,
        "the picture at 90 is the same as at 0 ({changed})"
    );

    // ◀ ▶: 이전·다음 키프레임으로.
    e.seek(45);
    button(&mut e, "비율 이전 키프레임");
    assert_eq!(e.app().project().playhead(), SeqFrame(0));
    button(&mut e, "비율 다음 키프레임");
    assert_eq!(e.app().project().playhead(), SeqFrame(90));
    // ◆: 45에 넣고 다시 누르면 뺀다.
    e.seek(45);
    button(&mut e, "비율 키프레임 추가/제거");
    assert_eq!(keys(&e), [0, 45, 90]);
    assert_eq!(e.labels().last(), Some(&"키프레임 추가/제거"));
    button(&mut e, "비율 키프레임 추가/제거");
    assert_eq!(keys(&e), [0, 90]);
    // 작은 타임라인의 ◆를 누르면 그 자리로 간다.
    button(&mut e, "비율 키프레임 2");
    assert_eq!(e.app().project().playhead(), SeqFrame(90));

    // 키프레임 영역: 오른쪽 클릭 ▸ 베지어(누른 키프레임만).
    let key_at = |e: &Editor, n: usize| {
        e.harness
            .get_by_role_and_label(Role::Button, &format!("비율 키프레임 {n}"))
            .rect()
            .center()
    };
    let interps = |e: &Editor| -> Vec<Interp> {
        let seq = e.app().project().sequence().unwrap();
        seq.clip(clip)
            .unwrap()
            .1
            .keyframes
            .scale
            .iter()
            .map(|k| k.interp)
            .collect()
    };
    let p = key_at(&e, 1);
    e.right_click(p);
    e.harness.get_by_label("베지어").click();
    e.steps(2);
    assert_eq!(e.labels().last(), Some(&"키프레임 보간"));
    assert_eq!(interps(&e), [Interp::Bezier, Interp::Linear]);
    // 두 번째 키프레임을 왼쪽으로 끌면 함께 고른 것이 프레임 단위로 옮겨진다(놓을 때 한 번).
    let (from, first) = (key_at(&e, 2), key_at(&e, 1));
    let to = from - vec2((from.x - first.x) / 3.0, 0.0);
    e.drag(from, to);
    assert_eq!(e.labels().last(), Some(&"키프레임 이동"));
    let moved = keys(&e);
    assert!(moved[1] < 90 && moved[1] > 30, "{moved:?}");
    // 오른쪽 클릭 ▸ 지우기.
    let p = key_at(&e, 2);
    e.right_click(p);
    e.harness.get_by_label("지우기").click();
    e.steps(2);
    assert_eq!(e.labels().last(), Some(&"키프레임 지우기"));
    assert_eq!(keys(&e), [0]);
    common::check_names(&e.harness);

    // 시계를 끄면 키프레임이 사라지고 재생 헤드 자리의 값이 남는다.
    button(&mut e, "비율 애니메이션 전환");
    assert!(keys(&e).is_empty());
}

#[test]
fn keyframes_are_cut_copied_pasted_and_deleted_in_effect_controls() {
    let mut e = editor();
    let clip = e.app().project().sequence().unwrap().video_tracks()[0].clips()[0].id;
    // 비율 키프레임의 (시퀀스 프레임, 값).
    let keys = |e: &Editor| -> Vec<(i64, i32)> {
        let seq = e.app().project().sequence().unwrap();
        let c = seq.clip(clip).unwrap().1;
        c.keyframes
            .scale
            .iter()
            .map(|k| (c.key_frame(k.at, seq.frame_rate()).0, k.value.0))
            .collect()
    };
    let key = |n: usize| format!("비율 키프레임 {n}");
    e.harness
        .get_by_role_and_label(Role::Button, "비율 애니메이션 전환")
        .click();
    e.steps(2);
    e.seek(90);
    e.drag_number("비율", -100.0);
    let [(0, big), (90, small)] = keys(&e)[..] else {
        panic!("{:?}", keys(&e))
    };

    // 둘을 골라(Shift로 더한다) ⌘C, 재생 헤드를 200으로 옮기고 패널을 다시 눌러 ⌘V: 가장 앞이 재생 헤드에.
    e.harness.get_by_role_and_label(Role::Button, &key(1)).click();
    e.steps(2);
    e.harness
        .get_by_role_and_label(Role::Button, &key(2))
        .click_modifiers(Modifiers::SHIFT);
    e.steps(2);
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::C);
    e.steps(2);
    e.seek(200);
    e.tab("효과 컨트롤");
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::V);
    e.steps(2);
    assert_eq!(e.labels().last(), Some(&"키프레임 붙여넣기"));
    assert_eq!(keys(&e), [(0, big), (90, small), (200, big), (290, small)]);

    // Delete는 고른 키프레임(0, 90)을 지운다.
    e.harness.key_press(Key::Delete);
    e.steps(2);
    assert_eq!(e.labels().last(), Some(&"키프레임 지우기"));
    assert_eq!(keys(&e), [(200, big), (290, small)]);

    // 오른쪽 클릭 ▸ 잘라내기(누른 것만 골라진다), 오른쪽 클릭 ▸ 붙여넣기는 재생 헤드(200)에.
    let p = e.harness.get_by_role_and_label(Role::Button, &key(1)).rect().center();
    e.right_click(p);
    e.harness.get_by_label("잘라내기").click();
    e.steps(2);
    assert_eq!(keys(&e), [(290, small)]);
    let p = e.harness.get_by_role_and_label(Role::Button, &key(1)).rect().center();
    e.right_click(p);
    e.harness.get_by_label("붙여넣기").click();
    e.steps(2);
    assert_eq!(keys(&e), [(200, big), (290, small)]);
    common::check_names(&e.harness);
    // 키프레임을 고른 채 클립 선택을 풀면(효과 컨트롤이 빈다) Delete는 보이지 않는 키프레임을 지우지 않는다.
    e.harness.get_by_role_and_label(Role::Button, &key(1)).click();
    e.steps(2);
    e.harness.key_press(Key::Escape);
    e.steps(2);
    assert!(e.harness.query_by_role_and_label(Role::Button, &key(1)).is_none());
    e.tab("효과 컨트롤");
    e.harness.key_press(Key::Delete);
    e.steps(2);
    assert_eq!(keys(&e), [(200, big), (290, small)]);
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    e.steps(2);
    assert_eq!(keys(&e), [(290, small)]);
}

#[test]
fn time_remapping_speeds_up_a_segment_on_screen_and_ramps_into_it() {
    let mut e = editor();
    let clip = e.app().project().sequence().unwrap().video_tracks()[0].clips()[0].id;
    let length = |e: &Editor| e.app().project().sequence().unwrap().clip(clip).unwrap().1.frames;
    // 바꾸기 전 200의 그림(원본 200프레임).
    e.seek(200);
    e.wait_for_frame(200);
    let before = e.picture();

    // 120에서 시계를 켜면 그 자리에 키프레임, 뒤 구간을 200%로 하면 뒤 240프레임이 120프레임이 된다.
    e.seek(120);
    e.harness
        .get_by_role_and_label(Role::Button, "시간 다시 매기기 속도 애니메이션 전환")
        .click();
    e.steps(2);
    assert_eq!(e.labels().last(), Some(&"시간 다시 매기기"));
    e.type_number("시간 다시 매기기 속도", "200");
    e.harness.key_press(Key::Enter);
    e.steps(2);
    assert_eq!(e.labels().last(), Some(&"시간 다시 매기기 속도"));
    assert_eq!(length(&e), 240);
    // 프로그램 모니터: 160에 원본 200프레임(120 + 40×2)이 보인다.
    e.seek(160);
    e.wait_for_frame(160);
    let after = e.picture();
    let changed = after.iter().zip(&before).filter(|(a, b)| a.abs_diff(**b) > 30).count();
    assert!(
        changed < before.len() / 100,
        "160 does not show source frame 200 ({changed})"
    );

    // 키프레임 자리에서 속도 전환 10프레임: 전환이 원본 15프레임을 쓰고 나머지 225프레임은 200%.
    e.seek(120);
    e.type_number("속도 전환", "10");
    e.harness.key_press(Key::Enter);
    e.steps(2);
    assert_eq!(e.labels().last(), Some(&"속도 전환"));
    assert!((242..=243).contains(&length(&e)), "{}", length(&e));
    common::check_names(&e.harness);
    // 시계를 끄면 100%로 돌아간다(같은 원본 끝까지, 반올림으로 한 프레임 안쪽일 수 있다).
    e.harness
        .get_by_role_and_label(Role::Button, "시간 다시 매기기 속도 애니메이션 전환")
        .click();
    e.steps(2);
    assert!((359..=360).contains(&length(&e)), "{}", length(&e));
}

#[test]
fn sequence_settings_change_the_frame_size_name_and_sample_rate() {
    let mut e = editor();
    let picture = e.app().program_picture().unwrap();
    assert!(picture.width() > picture.height());
    // 시퀀스 ▸ 시퀀스 설정…: 지금 값으로 열리고, 못 바꾸는 항목은 흐리다.
    e.menu(&["시퀀스", "시퀀스 설정…"]);
    e.steps(2);
    common::check_names(&e.harness);
    e.harness.get_by_label("필드 없음 (프로그레시브 스캔)");
    // 색상 관리: 미디어 자동 톤 매핑을 끄고 HLG는 BT.2446-1 A로 바꾼다.
    e.harness
        .get_by_label("미디어 자동 톤 매핑 (HDR 및 로그를 SDR로)")
        .click();
    e.steps(2);
    e.harness.get_by_role_and_label(Role::ComboBox, "HLG를 SDR로").click();
    e.steps(2);
    e.harness.get_by_label("BT.2446-1 A(방송)").click();
    e.steps(2);
    // 세로(180×320)로 바꾸고 이름을 고친다. 홀수는 확인할 수 없다.
    e.type_number("프레임 크기 가로", "181");
    e.type_number("프레임 크기 세로", "320");
    e.harness.get_by_label("프레임 크기는 16–8192의 짝수여야 합니다.");
    e.type_number("프레임 크기 가로", "180");
    e.harness.get_by_role_and_label(Role::TextInput, "시퀀스 이름").click();
    e.steps(2);
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    e.harness
        .get_by_role_and_label(Role::TextInput, "시퀀스 이름")
        .type_text("세로 편집");
    e.steps(2);
    e.harness.get_by_role_and_label(Role::Button, "확인").click();
    e.steps(3);
    assert_eq!(e.labels().last(), Some(&"시퀀스 설정"));
    let seq = e.app().project().sequence().unwrap();
    let output = seq.output();
    assert_eq!(
        (output.width, output.height, seq.name.as_str()),
        (180, 320, "세로 편집")
    );
    assert_eq!(
        seq.sdr(),
        katarina_core::SdrConversion {
            tone_map: false,
            hlg: katarina_core::HlgSdr::Bt2446
        }
    );
    // 프로그램 모니터가 세로가 된다.
    let picture = e.app().program_picture().unwrap();
    assert!(picture.height() > picture.width(), "{picture:?}");
    // 실행 취소로 돌아간다.
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    e.steps(2);
    assert_eq!(e.app().project().sequence().unwrap().output().width, 320);
}

impl Editor {
    /// 패널 탭을 누른다(앞에 나온 탭은 이름 뒤에 패널 메뉴 표시 ≡가 붙는다).
    fn tab(&mut self, name: &str) {
        let open = format!("{name}≡");
        self.harness
            .get_all_by_role(Role::Tab)
            .find(|n| n.accesskit_node().label().is_some_and(|l| l == name || l == open))
            .unwrap_or_else(|| panic!("no tab {name:?}"))
            .click();
        self.steps(2);
    }

    /// 효과 패널의 검색 칸에 이름을 넣어 그 효과만 보이게 한다.
    fn find_effect(&mut self, name: &str) {
        self.tab("효과");
        self.harness.get_by_role_and_label(Role::TextInput, "효과 검색").click();
        self.steps(2);
        self.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
        self.steps(1);
        self.harness
            .get_by_role_and_label(Role::TextInput, "효과 검색")
            .type_text(name);
        self.steps(3);
    }

    /// (V1 클립, A1 클립)에 적용한 효과(종류, 켜짐, 값).
    fn fx(&self) -> (Vec<katarina_core::Fx>, Vec<katarina_core::Fx>) {
        let seq = self.app().project().sequence().unwrap();
        (
            seq.video_tracks()[0].clips()[0].fx.clone(),
            seq.audio_tracks()[0].clips()[0].fx.clone(),
        )
    }

    fn right_click(&mut self, p: Pos2) {
        use eframe::egui::{Event, PointerButton};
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
}

#[test]
fn effects_from_the_effects_panel_are_applied_changed_and_removed() {
    use katarina_core::FxKind;
    let mut e = editor();
    // 30번 장의 표시는 좌우가 다르다(뒤집으면 바뀐다).
    e.seek(30);
    e.wait_for_frame(30);
    let plain = e.picture();

    // 검색은 영어 이름도 찾는다. 가로 뒤집기를 두 번 누르면 고른 영상 클립에만 적용되고 화면이 바뀐다.
    e.find_effect("Horizontal");
    common::check_names(&e.harness);
    common::double_click_item(&mut e.harness, "가로 뒤집기");
    e.steps(2);
    assert_eq!(e.labels().last(), Some(&"효과 적용"));
    let (video, audio) = e.fx();
    assert_eq!(
        video.iter().map(|f| f.kind).collect::<Vec<_>>(),
        [FxKind::HorizontalFlip]
    );
    assert!(audio.is_empty());
    // 다른 자리를 갔다 와서 새로 그린 장을 본다.
    e.seek(60);
    e.wait_for_frame(60);
    e.seek(30);
    e.wait_for_frame(30);
    assert_ne!(e.picture(), plain);

    // 효과 컨트롤의 fx 단추로 끄면 원래 화면이다.
    e.tab("효과 컨트롤");
    common::check_names(&e.harness);
    e.harness
        .get_by_role_and_label(Role::Button, "가로 뒤집기 켜기/끄기")
        .click();
    e.steps(2);
    assert_eq!(e.labels().last(), Some(&"효과 켜기/끄기"));
    assert!(!e.fx().0[0].enabled);
    // 다른 자리를 갔다 와서 새로 그린 장을 본다.
    e.seek(60);
    e.wait_for_frame(60);
    e.seek(30);
    e.wait_for_frame(30);
    assert_eq!(e.picture(), plain);

    // 가우시안 흐림을 타임라인의 V1 클립으로 끌어 놓는다.
    e.find_effect("가우시안");
    let item = e
        .harness
        .get_by_role_and_label(Role::ListItem, "가우시안 흐림")
        .rect()
        .center();
    let clip = e
        .app()
        .timeline()
        .lane_point(e.app().project().sequence().unwrap(), "V1", 100)
        .unwrap();
    e.drag(item, clip);
    assert_eq!(e.labels().last(), Some(&"효과 적용"));
    let kinds: Vec<FxKind> = e.fx().0.iter().map(|f| f.kind).collect();
    assert_eq!(kinds, [FxKind::HorizontalFlip, FxKind::GaussianBlur]);

    // 흐림 정도를 입력하고, ↺로 되돌리고, 오른쪽 클릭 메뉴로 지운다.
    e.tab("효과 컨트롤");
    e.type_number("가우시안 흐림 흐림 정도", "20");
    e.harness.key_press(Key::Enter);
    e.steps(2);
    assert_eq!(e.labels().last(), Some(&"효과 매개변수 변경"));
    assert_eq!(e.fx().0[1].value(0), 200);
    e.harness
        .get_by_role_and_label(Role::Button, "가우시안 흐림 재설정")
        .click();
    e.steps(2);
    assert_eq!(e.labels().last(), Some(&"효과 재설정"));
    assert!(e.fx().0[1].is_default());
    // 효과 컨트롤의 이름 줄(효과 패널의 같은 이름 항목이 아니라).
    let heading = e
        .harness
        .get_all_by_label("가우시안 흐림")
        .find(|n| n.accesskit_node().role() == Role::Label)
        .unwrap()
        .rect()
        .center();
    e.right_click(heading);
    e.harness.get_by_role_and_label(Role::Button, "지우기").click();
    e.steps(2);
    assert_eq!(e.labels().last(), Some(&"효과 제거"));
    assert_eq!(e.fx().0.len(), 1);

    // 하이패스를 효과 컨트롤 패널에 끌어 놓으면 연결된 소리 클립에 적용되고 볼륨 아래에 보인다.
    e.find_effect("하이패스");
    let item = e
        .harness
        .get_by_role_and_label(Role::ListItem, "하이패스")
        .rect()
        .center();
    let panel = e
        .app()
        .panel_rect(katarina_app::dock::Panel::EffectControls)
        .unwrap()
        .center();
    e.drag(item, panel);
    assert_eq!(e.fx().1.iter().map(|f| f.kind).collect::<Vec<_>>(), [FxKind::Highpass]);
    e.tab("효과 컨트롤");
    e.harness.get_by_role_and_label(Role::SpinButton, "하이패스 차단");

    // 되돌리면 하나씩 사라진다.
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    e.steps(2);
    assert!(e.fx().1.is_empty());
    common::check_names(&e.harness);
}

#[test]
fn text_effects_take_their_text_from_effect_controls() {
    let mut e = editor();
    e.seek(30);
    e.wait_for_frame(30);
    let plain = e.picture();
    e.find_effect("Simple Text");
    common::double_click_item(&mut e.harness, "단순 텍스트");
    e.steps(2);
    assert_eq!(e.fx().0[0].text(0), "Simple Text");

    // 글자 칸에 새로 쓰고 Enter로 떠나면 한 번에 바뀐다.
    e.tab("효과 컨트롤");
    e.show(Role::TextInput, "단순 텍스트 텍스트");
    e.harness
        .get_by_role_and_label(Role::TextInput, "단순 텍스트 텍스트")
        .click();
    e.steps(2);
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    e.steps(1);
    e.harness
        .get_by_role_and_label(Role::TextInput, "단순 텍스트 텍스트")
        .type_text("안녕 Katarina");
    e.steps(2);
    // 쓰는 동안은 바뀌지 않는다.
    assert_eq!(e.fx().0[0].text(0), "Simple Text");
    e.harness.key_press(Key::Enter);
    e.steps(2);
    assert_eq!(e.labels().last(), Some(&"효과 매개변수 변경"));
    assert_eq!(e.fx().0[0].text(0), "안녕 Katarina");
    common::check_names(&e.harness);
    e.seek(60);
    e.wait_for_frame(60);
    e.seek(30);
    e.wait_for_frame(30);
    assert_ne!(e.picture(), plain);
}

#[test]
fn the_volume_line_on_audio_clips_sets_levels_and_keyframes() {
    let mut e = editor();
    let seq = e.app().project().sequence().unwrap();
    let a1 = seq.tracks().find(|t| t.name == "A1").unwrap().clips()[0].id;
    let point = |e: &Editor, frame: i64| {
        let seq = e.app().project().sequence().unwrap();
        e.app()
            .timeline()
            .volume_point(seq, "A1", frame)
            .expect("the volume line")
    };
    let clip = |e: &Editor| e.app().project().sequence().unwrap().clip(a1).unwrap().1.clone();
    // 선을 위로 끌면 볼륨이 커진다(한 단계).
    let before = e.labels().len();
    let p = point(&e, 100);
    e.drag(p, p - vec2(0.0, 12.0));
    assert!(clip(&e).effects.volume > 0, "{}", clip(&e).effects.volume);
    assert_eq!(e.labels().len(), before + 1);
    assert_eq!(e.labels().last(), Some(&"볼륨 변경"));

    // ⌘를 누르고 선을 누르면 키프레임(처음이면 시계를 켠다).
    let p = point(&e, 60);
    e.command_click(p);
    let p = point(&e, 180);
    e.command_click(p);
    assert_eq!(clip(&e).keyframes.volume.len(), 2);

    // 두 키프레임 사이의 선을 아래로 끌면 둘 다 내려간다(한 단계).
    let level = clip(&e).keyframes.volume[0].value.0;
    let before = e.labels().len();
    let p = point(&e, 120);
    e.drag(p, p + vec2(0.0, 14.0));
    let keys = clip(&e).keyframes.volume;
    assert!(keys[0].value.0 < level && keys[1].value.0 < level, "{keys:?}");
    assert_eq!(e.labels().len(), before + 1);
    assert_eq!(e.labels().last(), Some(&"키프레임 편집"));
    common::check_names(&e.harness);
}

#[test]
fn the_speed_line_on_a_remapped_clip_sets_speeds_and_moves_keyframes() {
    let mut e = editor();
    let v1 = e.app().project().sequence().unwrap().video_tracks()[0].clips()[0].id;
    let clip = |e: &Editor| e.app().project().sequence().unwrap().clip(v1).unwrap().1.clone();
    let line = |e: &Editor, frame: i64| {
        let seq = e.app().project().sequence().unwrap();
        e.app().timeline().speed_point(seq, "V1", frame)
    };
    let key = |e: &Editor, key: usize, right: bool| {
        let seq = e.app().project().sequence().unwrap();
        e.app()
            .timeline()
            .speed_key_point(seq, "V1", 0, key, right)
            .expect("the keyframe")
    };
    // 키프레임들이 보이는 프레임과 속도 전환.
    let keys = |e: &Editor| -> Vec<(i64, i64)> {
        let c = clip(e);
        let rate = e.app().project().sequence().unwrap().frame_rate();
        let keys = c.remap.as_ref().unwrap().keys.iter();
        keys.map(|k| (c.key_frame(k.at, rate).0, k.ramp)).collect()
    };
    // 시간 다시 매기기를 쓰지 않는 클립에는 선이 없다. 120에서 시계를 켜면 생긴다.
    assert!(line(&e, 200).is_none());
    e.seek(120);
    e.harness
        .get_by_role_and_label(Role::Button, "시간 다시 매기기 속도 애니메이션 전환")
        .click();
    e.steps(2);
    assert_eq!(keys(&e), [(120, 0)]);

    // 키프레임 뒤 구간의 선을 위로 12점 끌면 그 구간만 113%가 되고(한 단계) 클립이 짧아진다.
    let before = e.labels().len();
    let p = line(&e, 200).expect("the speed line");
    e.drag(p, p - vec2(0.0, 12.0));
    let remap = clip(&e).remap.unwrap();
    assert_eq!((remap.speed, remap.keys[0].speed), (10_000, 11_300));
    assert!((330..=334).contains(&clip(&e).frames), "{}", clip(&e).frames);
    assert_eq!(e.labels().len(), before + 1);
    assert_eq!(e.labels().last(), Some(&"시간 다시 매기기 속도"));

    // 키프레임의 왼쪽을 끌면 키프레임이 옮겨진다(한 단계).
    let before = e.labels().len();
    let frame_w = line(&e, 101).unwrap().x - line(&e, 100).unwrap().x;
    let p = key(&e, 0, false);
    e.drag(p, p + vec2(30.0 * frame_w, 0.0));
    assert!((149..=151).contains(&keys(&e)[0].0), "{:?}", keys(&e));
    assert_eq!(e.labels().len(), before + 1);
    assert_eq!(e.labels().last(), Some(&"키프레임 이동"));

    // 오른쪽을 끌면 그만큼의 속도 전환이 생긴다.
    let p = key(&e, 0, true);
    e.drag(p, p + vec2(10.0 * frame_w, 0.0));
    assert!((9..=11).contains(&keys(&e)[0].1), "{:?}", keys(&e));
    assert_eq!(e.labels().last(), Some(&"속도 전환"));
    // 전환이 생기면 오른쪽이 그만큼 떨어져 있다.
    assert!(key(&e, 0, true).x - key(&e, 0, false).x > 8.0 * frame_w);

    // ⌘를 누르고 선을 누르면 키프레임이 생기고, 그 키프레임을 ⌘로 누르면 빠진다.
    let p = line(&e, 60).unwrap();
    e.command_click(p);
    assert_eq!(keys(&e).len(), 2);
    assert_eq!(keys(&e)[0], (60, 0));
    let p = key(&e, 0, false);
    e.command_click(p);
    assert_eq!(keys(&e).len(), 1);
    assert_eq!(e.labels().last(), Some(&"키프레임 추가/제거"));

    // 효과 컨트롤의 키프레임 영역에서도 끌어 옮긴다. 누르기만 하면 재생 헤드가 그리로 간다.
    let was = keys(&e)[0].0;
    let mark = |e: &Editor| {
        let node = e.harness.get_by_label("시간 다시 매기기 속도 키프레임 1");
        node.rect().center()
    };
    let p = mark(&e);
    e.click(p);
    assert_eq!(e.app().project().playhead().0, was);
    e.drag(p, p - vec2(10.0, 0.0));
    assert!(keys(&e)[0].0 < was - 10, "{:?} from {was}", keys(&e));
    assert_eq!(e.labels().last(), Some(&"키프레임 이동"));
    assert!(mark(&e).x < p.x - 5.0);
    common::check_names(&e.harness);
}

#[test]
fn a_remap_keyframe_is_dragged_into_a_reverse_a_hold_and_a_curved_ramp() {
    let mut e = editor();
    let v1 = e.app().project().sequence().unwrap().video_tracks()[0].clips()[0].id;
    let clip = |e: &Editor| e.app().project().sequence().unwrap().clip(v1).unwrap().1.clone();
    let key0 = |e: &Editor| clip(e).remap.unwrap().keys[0];
    let line = |e: &Editor, frame: i64| {
        let seq = e.app().project().sequence().unwrap();
        e.app().timeline().speed_point(seq, "V1", frame).unwrap()
    };
    let handle = |e: &Editor, right: bool| {
        let seq = e.app().project().sequence().unwrap();
        e.app().timeline().speed_key_point(seq, "V1", 0, 0, right).unwrap()
    };
    e.seek(120);
    e.harness
        .get_by_role_and_label(Role::Button, "시간 다시 매기기 속도 애니메이션 전환")
        .click();
    e.steps(2);
    let frame_w = line(&e, 101).x - line(&e, 100).x;

    // ⌘로 키프레임을 오른쪽으로 20프레임 끌면 그만큼 거꾸로 갔다가 다시 온다(한 단계, 클립이 40프레임 길어진다).
    let before = e.labels().len();
    let p = handle(&e, false);
    e.drag_with(Modifiers::COMMAND, p, p + vec2(20.0 * frame_w, 0.0));
    assert!((19..=21).contains(&key0(&e).reverse), "{:?}", key0(&e));
    assert_eq!(clip(&e).frames, 360 + 2 * key0(&e).reverse);
    assert_eq!(e.labels().len(), before + 1);
    assert_eq!(e.labels().last(), Some(&"거꾸로 재생"));
    // 오른쪽 손잡이는 거꾸로 재생이 끝나는 곳에 있다.
    assert!(handle(&e, true).x - handle(&e, false).x > 38.0 * frame_w);

    // ⌥⌘로 끌면 그만큼 그 장에 멈춘다(거꾸로 재생은 없어진다).
    let p = handle(&e, false);
    e.drag_with(Modifiers::COMMAND | Modifiers::ALT, p, p + vec2(15.0 * frame_w, 0.0));
    assert!((14..=16).contains(&key0(&e).hold), "{:?}", key0(&e));
    assert_eq!(key0(&e).reverse, 0);
    assert_eq!(clip(&e).frames, 360 + key0(&e).hold);
    assert_eq!(e.labels().last(), Some(&"정지 구간"));

    // 효과 컨트롤에서도 적는다: 키프레임 자리에서 정지 구간 0(없앤다), 거꾸로 재생 10.
    e.seek(120);
    for (name, text) in [("정지 구간", "0"), ("거꾸로 재생", "10")] {
        e.type_number(name, text);
        e.harness.key_press(Key::Enter);
        e.steps(2);
    }
    assert_eq!((key0(&e).hold, key0(&e).reverse), (0, 10));
    assert_eq!(clip(&e).frames, 380);
    e.type_number("거꾸로 재생", "0");
    e.harness.key_press(Key::Enter);
    e.steps(2);
    assert_eq!(clip(&e).frames, 360);

    // 속도 전환(뒤 구간 200%, 40프레임)의 가운데 점을 오른쪽으로 끌면 곡선이 된다(1점에 1%).
    e.type_number("시간 다시 매기기 속도", "200");
    e.harness.key_press(Key::Enter);
    e.steps(2);
    e.type_number("속도 전환", "40");
    e.harness.key_press(Key::Enter);
    e.steps(2);
    let length = clip(&e).frames;
    let seq = e.app().project().sequence().unwrap();
    let p = e
        .app()
        .timeline()
        .speed_ease_point(seq, "V1", 0, 0)
        .expect("the curve handle");
    e.drag(p, p + vec2(30.0, 0.0));
    assert!((28..=32).contains(&key0(&e).ease), "{:?}", key0(&e));
    assert_eq!(e.labels().last(), Some(&"속도 전환 곡선"));
    assert_eq!(clip(&e).frames, length);
    e.type_number("전환 곡선", "100");
    e.harness.key_press(Key::Enter);
    e.steps(2);
    assert_eq!(key0(&e).ease, 100);
    common::check_names(&e.harness);
}

#[test]
fn a_stopped_analysis_is_resumed_from_the_status_bar() {
    let mut e = editor();
    // 분석을 멈추면 상태 표시줄에 그렇게 보이고, 다시 분석을 누르면 풀린다.
    katarina_media::analysis::cancel();
    e.steps(2);
    e.harness.get_by_label("클립 분석을 멈췄습니다.");
    e.harness.get_by_role_and_label(Role::Button, "다시 분석").click();
    e.steps(2);
    assert!(!katarina_media::analysis::cancelled());
    assert!(e.harness.query_by_label("클립 분석을 멈췄습니다.").is_none());
}

#[test]
fn the_motion_path_shows_position_keyframes_on_the_program_monitor() {
    let mut e = editor();
    let accent_pixels = |e: &mut Editor| {
        let image = e.harness.render().expect("render");
        let r = e.app().program_picture().unwrap();
        let ppp = image.width() as f32 / 1280.0;
        (r.top() as u32..r.bottom() as u32)
            .flat_map(|y| (r.left() as u32..r.right() as u32).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let p = image.get_pixel((x as f32 * ppp) as u32, (y as f32 * ppp) as u32);
                // 강조색 #2f6bdf 근처.
                p[0] < 90 && (80..140).contains(&p[1]) && p[2] > 190
            })
            .count()
    };
    let v1 = e.harness.get_by_role_and_label(Role::Button, "위치 애니메이션 전환");
    v1.click();
    e.steps(2);
    let before = accent_pixels(&mut e);
    e.seek(90);
    e.drag_number("위치 X", 120.0);
    e.steps(3);
    let after = accent_pixels(&mut e);
    assert!(after > before + 20, "path drawn: {before} → {after}");
}

#[test]
fn value_graphs_edit_keyframes_in_effect_controls() {
    let mut e = editor();
    let clip = e.app().project().sequence().unwrap().video_tracks()[0].clips()[0].id;
    let scale_keys = |e: &Editor| -> Vec<(i64, i32)> {
        let seq = e.app().project().sequence().unwrap();
        let c = seq.clip(clip).unwrap().1;
        c.keyframes
            .scale
            .iter()
            .map(|k| (c.key_frame(k.at, seq.frame_rate()).0, k.value.0))
            .collect()
    };
    let press = |e: &mut Editor, name: &str| {
        e.harness.get_by_role_and_label(Role::Button, name).click();
        e.steps(2);
    };
    press(&mut e, "비율 애니메이션 전환");
    e.seek(90);
    e.drag_number("비율", -100.0);
    assert_eq!(scale_keys(&e).len(), 2);
    // 그래프 표시: 값 그래프가 열린다.
    press(&mut e, "비율 그래프 표시");
    let plot = e.harness.get_by_role_and_label(Role::Canvas, "비율 값 그래프").rect();
    common::check_names(&e.harness);
    // 첫 키프레임(큰 값, 위쪽 12 % 여유)을 위로 끌면 값이 커진다(놓을 때 한 번).
    let first = pos_from(plot.left() + 1.0, plot.bottom() - plot.height() * (1.12 / 1.24));
    let before = e.labels().len();
    e.drag(first, first - vec2(0.0, 12.0));
    let keys = scale_keys(&e);
    assert!(keys[0].1 > 1000, "{keys:?}");
    assert_eq!(e.labels().len(), before + 1);
    assert_eq!(e.labels().last(), Some(&"키프레임 편집"));
    // 두 번 누르면 그 자리에 키프레임이 생긴다(곡선이 지나는 가운데 높이가 아닌 곳).
    let x = plot.left() + plot.width() * 45.0 / 360.0;
    common::double_click(&mut e.harness, pos_from(x, plot.top() + plot.height() * 0.3));
    let keys = scale_keys(&e);
    assert_eq!(keys.len(), 3, "{keys:?}");
}

fn pos_from(x: f32, y: f32) -> Pos2 {
    eframe::egui::pos2(x, y)
}

#[test]
fn effect_parameters_take_keyframes_in_effect_controls() {
    let mut e = editor();
    e.find_effect("가우시안");
    let item = e
        .harness
        .get_by_role_and_label(Role::ListItem, "가우시안 흐림")
        .rect()
        .center();
    let clip = e
        .app()
        .timeline()
        .lane_point(e.app().project().sequence().unwrap(), "V1", 100)
        .unwrap();
    e.drag(item, clip);
    e.tab("효과 컨트롤");
    let press = |e: &mut Editor, name: &str| {
        e.show(Role::Button, name);
        e.harness.get_by_role_and_label(Role::Button, name).click();
        e.steps(2);
    };
    // 흐림 방향(선택)에는 시계가 없다.
    assert!(
        e.harness
            .query_by_label("가우시안 흐림 흐림 방향 애니메이션 전환")
            .is_none()
    );
    // 시계를 켜고, 30번째 프레임에서 값을 바꾸면 키프레임이 둘.
    press(&mut e, "가우시안 흐림 흐림 정도 애니메이션 전환");
    assert_eq!(e.labels().last(), Some(&"애니메이션 전환"));
    e.seek(30);
    e.type_number("가우시안 흐림 흐림 정도", "20");
    e.harness.key_press(Key::Enter);
    e.steps(2);
    let keys = |e: &Editor| e.fx().0[0].keys.get(&0).map_or(0, Vec::len);
    assert_eq!(keys(&e), 2);
    assert_eq!(e.fx().0[0].value(0), 0, "the static value stays");
    // 키프레임 영역에 둘이 보인다.
    assert!(e.harness.query_by_label("가우시안 흐림 흐림 정도 키프레임 2").is_some());
    common::check_names(&e.harness);
    // ◆로 사이에 하나 더, ◀로 앞 키프레임에 간다.
    e.seek(15);
    press(&mut e, "가우시안 흐림 흐림 정도 키프레임 추가/제거");
    assert_eq!(keys(&e), 3);
    assert_eq!(e.labels().last(), Some(&"키프레임 추가/제거"));
    press(&mut e, "가우시안 흐림 흐림 정도 이전 키프레임");
    assert_eq!(e.app().project().playhead(), SeqFrame(0));
    // 그래프 표시: 값 그래프에서 두 번 누르면 그 자리에 키프레임이 생긴다. 흐림 방향(선택)에는 그래프가 없다.
    assert!(
        e.harness
            .query_by_label("가우시안 흐림 흐림 방향 그래프 표시")
            .is_none()
    );
    press(&mut e, "가우시안 흐림 흐림 정도 그래프 표시");
    e.steps(2);
    let plot = e
        .harness
        .get_by_role_and_label(Role::Canvas, "가우시안 흐림 흐림 정도 값 그래프")
        .rect();
    common::check_names(&e.harness);
    let before = keys(&e);
    let x = plot.left() + plot.width() * 45.0 / 360.0;
    common::double_click(&mut e.harness, pos_from(x, plot.top() + plot.height() * 0.3));
    assert_eq!(keys(&e), before + 1);
    assert_eq!(e.labels().last(), Some(&"효과 매개변수 변경"));
    // 시계를 끄면 키프레임이 지워지고 재생 헤드의 값이 남는다.
    e.seek(30);
    press(&mut e, "가우시안 흐림 흐림 정도 애니메이션 전환");
    assert_eq!(keys(&e), 0);
    assert_eq!(e.fx().0[0].value(0), 200);
    assert!(e.harness.query_by_label("가우시안 흐림 흐림 정도 값 그래프").is_none());
}

#[test]
fn attributes_are_pasted_from_a_copied_clip_and_removed_through_their_dialogs() {
    let mut e = editor();
    e.seek(120);
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::K);
    e.steps(3);
    // 왼쪽 조각의 불투명도와 소리 레벨을 바꾸고 복사한다.
    let lane = |e: &Editor, track: &str, frame: i64| {
        let seq = e.app().project().sequence().unwrap();
        e.app().timeline().lane_point(seq, track, frame).unwrap()
    };
    let left = lane(&e, "V1", 60);
    e.click(left);
    e.drag_number("불투명도", -100.0);
    e.drag_number("레벨", -80.0);
    let piece = |e: &Editor, n: usize| {
        let seq = e.app().project().sequence().unwrap();
        (
            seq.video_tracks()[0].clips()[n].effects,
            seq.audio_tracks()[0].clips()[n].effects,
        )
    };
    let (copied_video, copied_audio) = piece(&e, 0);
    assert!(copied_video.opacity < 1000 && copied_audio.volume < 0);
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::C);
    e.steps(2);

    // 오른쪽 조각에 ⌥⌘V: 볼륨을 끄고 붙이면 불투명도만 따라온다.
    let right = lane(&e, "V1", 200);
    e.click(right);
    e.harness
        .key_press_modifiers(Modifiers::COMMAND | Modifiers::ALT, Key::V);
    e.steps(3);
    e.harness.get_by_label("속성 붙여넣기");
    e.harness.get_by_role_and_label(Role::CheckBox, "볼륨").click();
    e.steps(2);
    e.harness.get_by_role_and_label(Role::Button, "확인").click();
    e.steps(3);
    assert_eq!(e.labels().last(), Some(&"특성 붙여넣기"));
    let (video, audio) = piece(&e, 1);
    assert_eq!(video.opacity, copied_video.opacity);
    assert_eq!(audio.volume, 0);

    // 편집 ▸ 특성 제거…: 불투명도가 기본값으로 돌아간다.
    e.menu(&["편집", "특성 제거…"]);
    e.harness.get_by_label("속성 제거");
    e.harness.get_by_role_and_label(Role::Button, "확인").click();
    e.steps(3);
    assert_eq!(e.labels().last(), Some(&"특성 제거"));
    assert_eq!(piece(&e, 1).0, Effects::default());
    assert_eq!(piece(&e, 0).0.opacity, copied_video.opacity);
}

/// 불투명도 50 %인 프리미어 사전 설정 하나와 Katarina에 없는 효과뿐인 사전 설정 하나.
const PREMIERE_PRESETS: &str = r#"<PremiereData Version="3">
	<TreeItem ObjectID="1"><TreeItemBase><Name>Half</Name><Data ObjectRef="2"/></TreeItemBase></TreeItem>
	<FilterPresetItem ObjectID="2"><FilterPresets><FilterPreset ObjectRef="3"/></FilterPresets></FilterPresetItem>
	<FilterPreset ObjectID="3"><FilterMatchName>AE.ADBE Opacity</FilterMatchName><Component ObjectRef="4"/></FilterPreset>
	<VideoFilterComponent ObjectID="4"><Component><DisplayName>Opacity</DisplayName><Params><Param Index="0" ObjectRef="5"/></Params></Component></VideoFilterComponent>
	<VideoComponentParam ObjectID="5"><ParameterID>1</ParameterID><Name>Opacity</Name><CurrentValue>50.</CurrentValue></VideoComponentParam>
	<TreeItem ObjectID="6"><TreeItemBase><Name>Plugin Glow</Name><Data ObjectRef="7"/></TreeItemBase></TreeItem>
	<FilterPresetItem ObjectID="7"><FilterPresets><FilterPreset ObjectRef="8"/></FilterPresets></FilterPresetItem>
	<FilterPreset ObjectID="8"><FilterMatchName>BCC Glow</FilterMatchName><Component ObjectRef="9"/></FilterPreset>
	<VideoFilterComponent ObjectID="9"><Component><DisplayName>BCC Glow</DisplayName><Params/></Component></VideoFilterComponent>
</PremiereData>"#;

#[test]
fn effect_presets_are_applied_saved_exported_and_imported_from_the_effects_panel() {
    use katarina_core::FxKind;
    let files = tempfile::tempdir().unwrap();
    let exported = files.path().join("내보낸 흐림.json");
    let premiere = files.path().join("Premiere.prfpset");
    std::fs::write(&premiere, PREMIERE_PRESETS).unwrap();
    let mut e = editor_with(|services| Services {
        pick_effect_preset_export: Box::new({
            let exported = exported.clone();
            move |name: &str| {
                assert_eq!(name, "내 흐림.json", "the preset's name is suggested");
                Some(exported.clone())
            }
        }),
        pick_effect_presets: Box::new({
            let picked = vec![exported.clone(), premiere.clone()];
            move || picked.clone()
        }),
        ..services
    });

    // 사전 설정 ▸ 흐림 ▸ 흐림 인을 두 번 누르면 고른 영상 클립의 처음 1초에 흐림 키프레임이 생긴다.
    e.find_effect("흐림 인");
    common::check_names(&e.harness);
    common::double_click_item(&mut e.harness, "흐림 인");
    e.steps(2);
    assert_eq!(e.labels().last(), Some(&"프리셋 적용"));
    let (video, audio) = e.fx();
    assert_eq!(video.iter().map(|f| f.kind).collect::<Vec<_>>(), [FxKind::GaussianBlur]);
    assert!(audio.is_empty());
    let keys: Vec<(i64, i32)> = video[0].keys[&0].iter().map(|k| (k.at.0, k.value.0)).collect();
    assert_eq!(keys, [(0, 600), (katarina_core::TICKS_PER_SECOND as i64, 0)]);

    // 효과 컨트롤 ▸ 가우시안 흐림 이름의 오른쪽 클릭 메뉴로 사전 설정을 저장한다.
    e.tab("효과 컨트롤");
    let heading = e
        .harness
        .get_all_by_label("가우시안 흐림")
        .find(|n| n.accesskit_node().role() == Role::Label)
        .unwrap()
        .rect()
        .center();
    e.right_click(heading);
    e.harness.get_by_role_and_label(Role::Button, "프리셋 저장…").click();
    e.steps(3);
    common::check_names(&e.harness);
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    e.steps(1);
    e.harness
        .get_by_role_and_label(Role::TextInput, "이름")
        .type_text("내 흐림");
    e.steps(2);
    e.harness.get_by_role_and_label(Role::Button, "확인").click();
    e.steps(3);
    assert!(e.harness.query_by_label("프리셋 저장").is_none(), "the dialog closed");

    // 저장한 사전 설정은 효과 패널에 보이고, 오른쪽 클릭 메뉴로 파일에 내보낸다.
    e.find_effect("내 흐림");
    let item = e.harness.get_by_role_and_label(Role::ListItem, "내 흐림").rect();
    e.right_click(eframe::egui::pos2(item.left() + 40.0, item.center().y));
    e.harness
        .get_by_role_and_label(Role::Button, "프리셋 내보내기…")
        .click();
    e.steps(2);
    let text = std::fs::read_to_string(&exported).unwrap();
    assert!(
        text.contains("katarina.effect-presets") && text.contains("내 흐림"),
        "{text}"
    );

    // 사전 설정 가져오기…로 내보낸 파일과 프리미어 파일을 함께 가져온다. 같은 이름은 번호가 붙고, 플러그인뿐인
    // 사전 설정은 건너뛰었다고 알린다.
    e.harness.get_by_role_and_label(Role::TextInput, "효과 검색").click();
    e.steps(1);
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    e.harness.key_press(Key::Backspace);
    e.steps(2);
    // 검색하는 동안 열린 사전 설정 폴더는 열린 채다.
    e.harness
        .get_by_role_and_label(Role::ListItem, "프리셋 가져오기…")
        .click();
    e.steps(3);
    e.harness.get_by_label_contains("Plugin Glow");
    e.harness.get_by_role_and_label(Role::Button, "확인").click();
    e.steps(2);
    e.find_effect("내 흐림");
    e.harness.get_by_role_and_label(Role::ListItem, "내 흐림 (2)");

    // 가져온 Half를 효과 컨트롤 패널에 끌어 놓으면 고른 클립의 불투명도가 50 %가 된다.
    e.find_effect("Half");
    let item = e.harness.get_by_role_and_label(Role::ListItem, "Half").rect();
    let panel = e
        .app()
        .panel_rect(katarina_app::dock::Panel::EffectControls)
        .unwrap()
        .center();
    e.drag(eframe::egui::pos2(item.left() + 40.0, item.center().y), panel);
    assert_eq!(e.labels().last(), Some(&"프리셋 적용"));
    assert_eq!(e.effects().0.opacity, 500);
    common::check_names(&e.harness);
}

/// 프리셋 ▸ 프리셋 패널 열기: 폴더와 검색으로 고르고, 별로 즐겨찾기에 넣고, 두 번 눌러 고른 클립에 적용하고, 트랙의 빈 곳에
/// 끌어 놓으면 그 자리에 조정 레이어가 생긴다.
#[test]
fn the_effect_presets_panel_filters_favorites_applies_and_drops_adjustment_layers() {
    use katarina_core::FxKind;
    let mut e = editor();
    e.menu(&["프리셋", "프리셋 패널 열기"]);
    common::check_names(&e.harness);
    let count = |e: &Editor, n: usize| {
        let text = format!("프리셋 {n}개");
        assert!(e.harness.query_by_label(&text).is_some(), "expected {text}");
    };
    count(&e, 10);

    // 폴더를 고르면 그 폴더의 것만, 검색하면 폴더와 상관없이 맞는 것이 보인다.
    e.harness.get_by_role_and_label(Role::ListItem, "흐림").click();
    e.steps(2);
    count(&e, 2);
    assert!(e.harness.query_by_label("페이드 인").is_none());
    e.harness.get_by_role_and_label(Role::TextInput, "프리셋 검색").click();
    e.steps(2);
    e.harness
        .get_by_role_and_label(Role::TextInput, "프리셋 검색")
        .type_text("페이드");
    e.steps(2);
    count(&e, 2);
    assert!(e.harness.query_by_label("페이드 인").is_some());
    assert!(e.harness.query_by_label("흐림 인").is_none());

    // 별을 누르면 즐겨찾기에 들어간다.
    e.harness.get_by_role_and_label(Role::ListItem, "모두").click();
    e.steps(2);
    e.show(Role::ListItem, "페이드 아웃");
    let cell = e.harness.get_by_role_and_label(Role::ListItem, "페이드 아웃").rect();
    e.harness
        .get_all_by_role_and_label(Role::Button, "즐겨찾기에 넣기")
        .find(|n| cell.contains(n.rect().center()))
        .unwrap()
        .click();
    e.steps(2);
    e.harness.get_by_role_and_label(Role::ListItem, "즐겨찾기").click();
    e.steps(2);
    count(&e, 1);
    assert!(e.harness.query_by_label("즐겨찾기에서 빼기").is_some());
    e.harness.get_by_role_and_label(Role::ListItem, "모두").click();
    e.steps(2);

    // 두 번 누르면 고른 V1 클립에 적용한다.
    e.show(Role::ListItem, "흐림 인");
    common::double_click_item(&mut e.harness, "흐림 인");
    e.steps(2);
    assert_eq!(e.labels().last(), Some(&"프리셋 적용"));
    assert_eq!(e.fx().0.last().map(|f| f.kind), Some(FxKind::GaussianBlur));

    // V2의 빈 곳(60번 장)에 끌어 놓으면 그 자리부터 5초짜리 조정 레이어에 적용된다.
    e.show(Role::ListItem, "페이드 인");
    let item = e
        .harness
        .get_by_role_and_label(Role::ListItem, "페이드 인")
        .rect()
        .center();
    let lane = e
        .app()
        .timeline()
        .lane_point(e.app().project().sequence().unwrap(), "V2", 60)
        .unwrap();
    e.drag(item, lane);
    assert_eq!(e.labels().last(), Some(&"프리셋 조정 레이어"));
    let project = e.app().project();
    let items = project.synthetic_items();
    assert_eq!(items.len(), 1);
    let seq = project.sequence().unwrap();
    let layer = &seq.tracks().find(|t| t.name == "V2").unwrap().clips()[0];
    assert_eq!(layer.asset, items[0].id);
    assert_eq!(
        layer.frames,
        katarina_core::defaults::get().still.frames(seq.frame_rate())
    );
    assert!(layer.start.0.abs_diff(60) <= 2, "{:?}", layer.start);
    assert_eq!(layer.keyframes.opacity.len(), 2);
}

/// 프리셋 ▸ 프리셋 패널 열기, 칸을 한 번 누르면 프로그램 모니터가 고른 클립에 그 프리셋을 건 모습을 되풀이 재생한다
/// (적용하지는 않는다). 같은 칸을 다시 누르거나 Esc를 누르면 끝난다.
#[test]
fn clicking_a_preset_plays_it_in_the_program_monitor() {
    let mut e = editor();
    e.menu(&["프리셋", "프리셋 패널 열기"]);
    let edits = e.labels().len();
    e.show(Role::ListItem, "흐림 인");
    let click = |e: &mut Editor| {
        e.harness.get_by_role_and_label(Role::ListItem, "흐림 인").click();
        e.steps(2);
    };
    click(&mut e);
    assert_eq!(e.app().preset_preview_name(), Some("흐림 인"));
    assert!(!e.app().player_snapshot().is_some_and(|s| s.playing));
    // 장이 넘어가다가 끝에서 처음으로 돌아간다.
    let started = Instant::now();
    let mut frames: Vec<i64> = Vec::new();
    while !frames.windows(2).any(|w| w[1] < w[0]) {
        assert!(started.elapsed() < Duration::from_secs(30), "did not loop: {frames:?}");
        e.harness.step();
        std::thread::sleep(Duration::from_millis(10));
        if let Some(frame) = e.app().preset_preview_frame()
            && frames.last() != Some(&frame)
        {
            frames.push(frame);
        }
    }
    assert!(frames.len() > 5, "{frames:?}");
    assert_eq!(e.labels().len(), edits);
    // 다시 누르면 끝나고, 또 누르면 다시 시작한다. Esc로도 끝난다.
    click(&mut e);
    assert_eq!(e.app().preset_preview_name(), None);
    click(&mut e);
    assert_eq!(e.app().preset_preview_name(), Some("흐림 인"));
    e.harness.key_press(eframe::egui::Key::Escape);
    e.steps(2);
    assert_eq!(e.app().preset_preview_name(), None);
    assert_eq!(e.labels().len(), edits);
}
