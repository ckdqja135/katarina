//! 새 버전 알림과 앱 안 업데이트. 네트워크 대신 확인 결과와 설치 결과를 정해 두고, 실제 앱 화면에서 알림 카드와
//! 상태 표시줄을 본다.
//!
//! `KATARINA_UI_SCREENSHOTS` 환경 변수가 있으면 알림이 뜬 화면을
//! `target/tmp/ui-screenshots/update-notice.png`로 저장한다.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eframe::egui::{self, OutputCommand};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::{CheckUpdate, InstallUpdate, KatarinaApp, Services};

mod common;

fn app(check_update: CheckUpdate) -> Harness<'static, KatarinaApp> {
    let services = Services {
        check_update,
        ..common::services()
    };
    common::harness(services)
}

fn app_installing(install_update: InstallUpdate) -> Harness<'static, KatarinaApp> {
    let services = Services {
        check_update: |_| Some("v9.0.0".to_string()),
        install_update,
        ..common::services()
    };
    common::harness(services)
}

/// 알림 카드의 단추(상태 표시줄에도 같은 이름의 단추가 있을 수 있다: 카드가 나중에 그려진다).
fn card_button(harness: &Harness<'static, KatarinaApp>, label: &str) -> egui::Rect {
    harness
        .get_all_by_label(label)
        .filter(|n| n.accesskit_node().role() == egui::Role::Button)
        .map(|n| n.rect())
        .min_by(|a, b| a.top().total_cmp(&b.top()))
        .unwrap_or_else(|| panic!("no {label} button"))
}

fn press(harness: &mut Harness<'static, KatarinaApp>, label: &str) {
    let at = card_button(harness, label).center();
    harness.hover_at(at);
    harness.step();
    harness.drag_at(at);
    harness.step();
    harness.drop_at(at);
    harness.run_steps(2);
}

fn wait_for(harness: &mut Harness<'static, KatarinaApp>, label: &str) {
    let started = Instant::now();
    while harness.query_by_label(label).is_none() {
        assert!(started.elapsed() < Duration::from_secs(10), "no {label}");
        harness.step();
    }
}

fn opened_urls(harness: &Harness<'static, KatarinaApp>) -> Vec<String> {
    harness
        .output()
        .platform_output
        .commands
        .iter()
        .filter_map(|command| match command {
            OutputCommand::OpenUrl(open) => Some(open.url.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_newer_release_shows_an_update_card_and_button() {
    let mut harness = app(|_| Some("v9.0.0".to_string()));
    wait_for(&mut harness, "새 버전(v9.0.0)이 나왔습니다.");
    // 카드는 처음 한 장을 크기 재기에 써서 상태 표시줄보다 한 장 늦게 보인다.
    wait_for(&mut harness, "받을 수 있는 버전: v9.0.0");
    common::check_names(&harness);
    if std::env::var_os("KATARINA_UI_SCREENSHOTS").is_some() {
        let shots = Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-screenshots");
        std::fs::create_dir_all(&shots).unwrap();
        harness
            .render()
            .expect("render")
            .save(shots.join("update-notice.png"))
            .unwrap();
    }
    // 카드와 상태 표시줄에 업데이트 단추가 있다.
    assert_eq!(harness.get_all_by_label("업데이트").count(), 2);

    // 나중에를 누르면 카드는 닫히고 상태 표시줄의 단추만 남는다.
    press(&mut harness, "나중에");
    assert!(harness.query_by_label("새 버전이 나왔습니다").is_none());
    assert!(opened_urls(&harness).is_empty());
    harness.get_by_label("새 버전(v9.0.0)이 나왔습니다.");
    assert_eq!(harness.get_all_by_label("업데이트").count(), 1);
}

#[test]
fn an_update_that_cannot_install_offers_the_download_page() {
    // 테스트의 설치는 언제나 실패한다(common::services).
    let mut harness = app(|_| Some("v9.0.0".to_string()));
    wait_for(&mut harness, "새 버전이 나왔습니다");
    press(&mut harness, "업데이트");
    wait_for(&mut harness, "업데이트하지 못했습니다");
    harness.get_by_label("no updates in tests");
    common::check_names(&harness);
    harness.get_by_label("내려받기").click();
    harness.step();
    assert_eq!(
        opened_urls(&harness),
        ["https://github.com/ckdqja135/katarina/releases/latest"]
    );
    harness.step();
    assert!(
        harness.query_by_label("업데이트하지 못했습니다").is_none(),
        "the card closes"
    );
    // 상태 표시줄에는 받기 링크가 남는다.
    harness.get_by_label("받기");
}

static RELAUNCHED: AtomicBool = AtomicBool::new(false);

#[test]
fn an_installed_update_restarts_the_app() {
    let mut harness = app_installing(|progress, _| {
        for step in 1..=4 {
            progress(step as f32 / 4.0);
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(Box::new(|| RELAUNCHED.store(true, Ordering::SeqCst)))
    });
    wait_for(&mut harness, "새 버전이 나왔습니다");
    press(&mut harness, "업데이트");
    wait_for(&mut harness, "업데이트를 설치했습니다");
    harness.get_by_label("다시 시작하면 v9.0.0이(가) 열립니다.");
    harness.get_by_label("새 버전(v9.0.0)을 설치했습니다.");
    common::check_names(&harness);
    assert!(!RELAUNCHED.load(Ordering::SeqCst), "nothing restarts before asked");
    // 저장하지 않은 변경이 없으면 묻지 않고 다시 시작한다.
    press(&mut harness, "다시 시작");
    assert!(!harness.state().is_asking());
    assert!(RELAUNCHED.load(Ordering::SeqCst));
}

#[test]
fn a_running_update_can_be_cancelled() {
    let mut harness = app_installing(|progress, cancel| {
        progress(0.3);
        while !cancel.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(5));
        }
        Err("cancelled".into())
    });
    wait_for(&mut harness, "새 버전이 나왔습니다");
    press(&mut harness, "업데이트");
    wait_for(&mut harness, "업데이트하는 중");
    // 진행률은 받는 스레드가 알린 뒤에 바뀐다.
    wait_for(&mut harness, "업데이트를 받는 중(30%)");
    common::check_names(&harness);
    press(&mut harness, "취소");
    // 취소하면 처음 알림으로 돌아간다(오류를 보이지 않는다).
    wait_for(&mut harness, "새 버전이 나왔습니다");
    assert!(harness.query_by_label("cancelled").is_none());
}

/// 작업하는 동안 나온 새 버전도 알린다. 처음 두 번은 없고 세 번째에 찾는다.
#[test]
fn a_release_published_while_working_is_noticed() {
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let services = Services {
        check_update: |_| (CALLS.fetch_add(1, Ordering::SeqCst) >= 2).then(|| "v9.1.0".to_string()),
        update_interval: Duration::from_millis(20),
        ..common::services()
    };
    let mut harness = common::harness(services);
    wait_for(&mut harness, "새 버전(v9.1.0)이 나왔습니다.");
    wait_for(&mut harness, "새 버전이 나왔습니다");
    // 찾은 뒤에는 더 묻지 않는다.
    let calls = CALLS.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(CALLS.load(Ordering::SeqCst), calls);
}

#[test]
fn no_notice_without_a_newer_release() {
    let mut harness = app(|_| None);
    for _ in 0..10 {
        harness.step();
    }
    assert!(harness.query_by_label("받기").is_none());
    assert!(harness.query_by_label("새 버전이 나왔습니다").is_none());
}
