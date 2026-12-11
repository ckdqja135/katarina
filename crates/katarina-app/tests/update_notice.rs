//! 새 버전 알림. 네트워크 대신 확인 결과를 정해 두고, 실제 앱 화면에서 알림 카드와 받기 링크를 본다.
//!
//! `KATARINA_UI_SCREENSHOTS` 환경 변수가 있으면 알림이 뜬 화면을
//! `target/tmp/ui-screenshots/update-notice.png`로 저장한다.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eframe::egui::OutputCommand;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use katarina_app::{CheckUpdate, KatarinaApp, Services};

mod common;

fn app(check_update: CheckUpdate) -> Harness<'static, KatarinaApp> {
    let services = Services {
        check_update,
        ..common::services()
    };
    common::harness(services)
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
fn a_newer_release_shows_a_download_link() {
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

    harness.get_by_label("받기").click();
    harness.step();
    assert_eq!(
        opened_urls(&harness),
        ["https://github.com/ckdqja135/katarina/releases/latest"]
    );
}

#[test]
fn the_notice_card_opens_the_download_page_or_waits_for_later() {
    let mut harness = app(|_| Some("v9.0.0".to_string()));
    wait_for(&mut harness, "새 버전이 나왔습니다");
    harness.get_by_label("내려받기").click();
    harness.step();
    assert_eq!(
        opened_urls(&harness),
        ["https://github.com/ckdqja135/katarina/releases/latest"]
    );
    harness.step();
    assert!(
        harness.query_by_label("새 버전이 나왔습니다").is_none(),
        "the card closes"
    );
    // 상태 표시줄의 링크는 남는다.
    harness.get_by_label("새 버전(v9.0.0)이 나왔습니다.");

    let mut harness = app(|_| Some("v9.0.0".to_string()));
    wait_for(&mut harness, "새 버전이 나왔습니다");
    harness.get_by_label("나중에").click();
    harness.run_steps(2);
    assert!(harness.query_by_label("새 버전이 나왔습니다").is_none());
    assert!(opened_urls(&harness).is_empty());
    harness.get_by_label("받기");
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
