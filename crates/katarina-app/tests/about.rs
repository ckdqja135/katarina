//! 도움말 ▸ Katarina 정보(FilmCraft와 같다): 정보 탭에 이름·버전·소스 코드와 문제 신고 링크, 오픈 소스 탭에 함께 들어간
//! 것과 그 라이선스가 보인다.

mod common;

use std::path::Path;

use eframe::egui::{OutputCommand, Role};
use egui_kittest::kittest::{NodeT, Queryable};

#[test]
fn about_shows_the_version_links_and_open_source_licenses() {
    let mut h = common::harness(common::services());
    h.step();
    for name in ["도움말", "Katarina 정보"] {
        h.get_all_by_role(Role::Button)
            .find(|n| n.accesskit_node().label().is_some_and(|l| l == name))
            .unwrap_or_else(|| panic!("no menu item {name}"))
            .click();
        for _ in 0..3 {
            h.step();
        }
    }
    h.get_by_label("Katarina");
    h.get_by_label(&format!("버전 {}", env!("CARGO_PKG_VERSION")));
    h.get_by_label("GitHub의 소스 코드").click();
    h.step();
    let opened: Vec<String> = h
        .output()
        .platform_output
        .commands
        .iter()
        .filter_map(|c| match c {
            OutputCommand::OpenUrl(open) => Some(open.url.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(opened, ["https://github.com/ckdqja135/katarina"]);

    h.get_by_label("오픈 소스").click();
    for _ in 0..2 {
        h.step();
    }
    h.get_by_label("FFmpeg");
    h.get_by_label("dav1d");
    h.get_by_label("LAME");
    assert_eq!(h.get_all_by_label("GNU GPL 2.0+").count(), 2);
    // 직접 빌드한 앱(테스트)에는 라이선스 폴더가 없다.
    assert!(
        h.get_by_role_and_label(Role::Button, "라이선스 폴더 보기")
            .accesskit_node()
            .is_disabled()
    );
    if std::env::var_os("KATARINA_UI_SCREENSHOTS").is_some() {
        let shots = Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-screenshots");
        std::fs::create_dir_all(&shots).unwrap();
        h.render().unwrap().save(shots.join("about.png")).unwrap();
    }
    common::check_names(&h);
    h.get_by_role_and_label(Role::Button, "닫기").click();
    for _ in 0..2 {
        h.step();
    }
    assert!(h.query_by_label("오픈 소스").is_none());
}
