//! 클립 ▸ 리믹스(FilmCraft와 같다): 리믹스 사용은 음악을 분석해 지금 길이로 리믹스하고, 리믹스 속성…은 목표 길이로
//! 다시 짜며(박자에 맞춰 한 박자 안), 리믹스 되돌리기는 원래 길이로 돌려놓는다. 영상 클립은 그대로다.

mod common;

use std::process::Command;
use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers, Pos2, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::{KatarinaApp, Services};
use katarina_core::Clip;
use katarina_media::remix::test_music;
use katarina_testkit as kit;

struct Editor {
    harness: Harness<'static, KatarinaApp>,
    _dir: tempfile::TempDir,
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

    fn lane(&self, track: &str, frame: i64) -> Pos2 {
        let seq = self.app().project().sequence().unwrap();
        self.app().timeline().lane_point(seq, track, frame).unwrap()
    }

    fn click_at(&mut self, p: Pos2) {
        self.harness.hover_at(p);
        self.steps(1);
        self.harness.drag_at(p);
        self.steps(1);
        self.harness.drop_at(p);
        self.steps(2);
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
                started.elapsed() < Duration::from_secs(120),
                "timed out waiting for {what}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        self.steps(2);
    }

    fn track_clip(&self, video: bool) -> Clip {
        let seq = self.app().project().sequence().unwrap();
        let tracks = if video { seq.video_tracks() } else { seq.audio_tracks() };
        tracks[0].clips()[0].clone()
    }
}

/// 32초 120 BPM 음악이 든 영상을 가져와 A1 클립을 고른 편집 화면.
fn editor() -> Editor {
    let dir = tempfile::tempdir().unwrap();
    let tools = kit::tools();
    let (music, _) = test_music(48_000, 120.0, 16, 5);
    let raw = dir.path().join("music.f32");
    let bytes: Vec<u8> = music[0]
        .iter()
        .zip(&music[1])
        .flat_map(|(l, r)| [l.to_le_bytes(), r.to_le_bytes()])
        .flatten()
        .collect();
    std::fs::write(&raw, bytes).unwrap();
    let source = dir.path().join("음악.mp4");
    kit::run(
        Command::new(&tools.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg("color=c=black:s=320x240:r=30:d=32")
            .args(["-f", "f32le", "-ar", "48000", "-ac", "2", "-i"])
            .arg(&raw)
            .args(["-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p"])
            .args(["-c:a", "aac", "-b:a", "192k", "-shortest"])
            .arg(&source),
    );
    std::fs::remove_file(&raw).unwrap();
    let mut queue = Some(source);
    let services = Services {
        pick_import: Box::new(move || queue.take()),
        ..common::services()
    };
    let mut harness = common::harness(services);
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
    let started = Instant::now();
    while harness.state().project().duration() < 900 {
        harness.step();
        assert!(started.elapsed() < Duration::from_secs(20), "the clip did not load");
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut e = Editor { harness, _dir: dir };
    e.steps(2);
    let clip = e.lane("A1", 200);
    e.click_at(clip);
    e
}

#[test]
fn remix_enables_retargets_and_reverts() {
    let mut e = editor();
    let original = e.track_clip(false);
    let video = e.track_clip(true);
    let rate = e.app().project().sequence().unwrap().frame_rate();

    // 리믹스 사용: 분석한 뒤 지금 길이 그대로 리믹스한다.
    e.menu(&["클립", "리믹스", "리믹스 사용"]);
    e.until("the analysis", |a| !a.is_remixing());
    let clip = e.track_clip(false);
    let remix = clip.remix.clone().expect("remixed");
    assert_eq!(remix.pieces.len(), 1, "{remix:?}");
    assert!(
        (clip.frames - original.frames).abs() <= 1,
        "{} vs {}",
        clip.frames,
        original.frames
    );

    // 리믹스 속성…: 20초로 다시 짠다(분석은 기억해 둔 것을 쓴다).
    e.menu(&["클립", "리믹스", "리믹스 속성…"]);
    common::check_names(&e.harness);
    e.harness.get_by_role_and_label(Role::SpinButton, "목표 길이").click();
    e.steps(2);
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    e.steps(1);
    e.harness
        .get_by_role_and_label(Role::SpinButton, "목표 길이")
        .type_text("20");
    e.steps(1);
    e.harness.key_press(Key::Tab);
    e.steps(2);
    e.harness.get_by_label("확인").click();
    e.steps(3);
    assert!(!e.app().is_remixing());
    let clip = e.track_clip(false);
    let remix = clip.remix.clone().expect("remixed");
    assert!(remix.pieces.len() >= 2, "{remix:?}");
    let seconds = clip.frames as f64 / rate.as_f64();
    assert!((seconds - 20.0).abs() <= 0.5, "{seconds}");
    assert_eq!(clip.start, original.start);
    assert_eq!(e.track_clip(true), video, "the video clip stays");
    let message = e.app().message().expect("a message").text.clone();
    assert!(message.ends_with("초로 리믹스했습니다."), "{message}");
    assert_eq!(e.app().project().history().last().map(|h| h.label), Some("리믹스"));

    // 리믹스 되돌리기.
    e.menu(&["클립", "리믹스", "리믹스 되돌리기"]);
    let back = e.track_clip(false);
    assert_eq!(
        (back.frames, back.source_in, back.remix),
        (original.frames, original.source_in, None)
    );
}

/// 리믹스 도구(FilmCraft와 같다): 음악 클립의 오른쪽 끝을 끌어 놓으면 분석한 뒤 박자에 맞춰 그 길이로 리믹스한다.
#[test]
fn the_remix_tool_remixes_a_music_clip_to_the_dragged_length() {
    use eframe::egui::{Event, PointerButton};
    let mut e = editor();
    let original = e.track_clip(false);
    let video = e.track_clip(true);
    let rate = e.app().project().sequence().unwrap().frame_rate();
    // 도구 패널의 잔물결 편집 도구 묶음을 오른쪽 클릭해 리믹스 도구를 고른다.
    let ripple = e
        .harness
        .get_by_role_and_label(Role::Button, "잔물결 편집 도구 (B)")
        .rect()
        .center();
    e.harness.hover_at(ripple);
    e.steps(1);
    for pressed in [true, false] {
        e.harness.event(Event::PointerButton {
            pos: ripple,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        e.steps(1);
    }
    e.steps(2);
    e.harness
        .get_all_by_role(Role::Button)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.ends_with("리믹스 도구")))
        .expect("the remix tool in the flyout")
        .click();
    e.steps(2);
    assert_eq!(e.app().tool(), katarina_app::timeline::Tool::Remix);

    // 끝을 20초(600프레임)로 끈다(줄 가운데의 볼륨 선은 피한다).
    let seq = e.app().project().sequence().unwrap();
    let above = eframe::egui::vec2(0.0, -10.0);
    let from = e.app().timeline().edge_point(seq, "A1", original.end().0).unwrap() + above;
    let to = e.app().timeline().edge_point(seq, "A1", 600).unwrap() + above;
    e.harness.hover_at(from);
    e.steps(1);
    e.harness.drag_at(from);
    e.steps(1);
    e.harness.hover_at(from + (to - from) * 0.5);
    e.steps(1);
    e.harness.hover_at(to);
    e.steps(1);
    e.harness.drop_at(to);
    e.steps(2);
    e.until("the analysis", |a| !a.is_remixing());
    let clip = e.track_clip(false);
    assert!(clip.remix.is_some(), "remixed");
    let seconds = clip.frames as f64 / rate.as_f64();
    assert!((seconds - 20.0).abs() <= 0.5, "{seconds}");
    assert_eq!(clip.start, original.start);
    assert_eq!(e.track_clip(true), video, "the video clip stays");
    assert_eq!(e.app().project().history().last().map(|h| h.label), Some("리믹스"));
}
