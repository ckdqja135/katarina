//! macOS 메뉴 막대 확인.
//!
//! 실제 앱을 macOS 메뉴 막대와 함께 띄운 뒤, 앱 안에서 AppKit의 메뉴 처리
//! (`NSMenu.performActionForItemAtIndex`)로 메뉴 항목을 차례로 실행하고 결과를 확인한다.
//! 사용자가 메뉴를 누를 때와 같은 경로(AppKit → muda → 앱)를 지나며, 다른 앱을 조종하거나
//! 화면을 캡처하지 않는다. 파일 대화상자 대신 정해 둔 경로를 쓴다. 끝나면 종료 메뉴로 창을
//! 닫고 단계별 결과를 출력한다.
//!
//! ```sh
//! cargo run -p katarina-app --example native_menu_check
//! ```

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("macOS에서만 실행한다.");
}

#[cfg(target_os = "macos")]
fn main() {
    std::process::exit(mac::run());
}

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use eframe::egui;
    use katarina_app::{KatarinaApp, Services};
    use katarina_export::ExportSettings;
    use katarina_media::AudioBackend;
    use katarina_testkit::{self as kit, ClipSpec};
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2_app_kit::{NSApplication, NSEventModifierFlags, NSMenu, NSMenuItem};
    use objc2_foundation::NSString;

    const TIMEOUT: Duration = Duration::from_secs(30);

    /// 단계 이름과 그 결과.
    type Results = Arc<Mutex<Vec<(String, Result<(), String>)>>>;
    /// 메뉴 항목의 단축키: (글자, ⌘, ⇧, ⌥).
    type Keys = (String, bool, bool, bool);

    /// 메뉴 경로(맨 위 메뉴 제목부터)로 항목을 찾는다. 항목과 그 항목이 든 메뉴를 돌려준다.
    fn find(path: &[&str]) -> Result<(Retained<NSMenu>, Retained<NSMenuItem>), String> {
        let mtm = MainThreadMarker::new().ok_or("not on the main thread")?;
        let mut menu = NSApplication::sharedApplication(mtm).mainMenu().ok_or("no main menu")?;
        for (depth, title) in path.iter().enumerate() {
            let item = menu
                .itemWithTitle(&NSString::from_str(title))
                .ok_or_else(|| format!("no menu item {:?}", &path[..=depth]))?;
            if depth + 1 == path.len() {
                return Ok((menu, item));
            }
            menu = item.submenu().ok_or_else(|| format!("{title:?} has no submenu"))?;
        }
        Err("empty path".into())
    }

    /// 항목을 AppKit의 메뉴 처리로 실행한다(사용자가 누른 것과 같다).
    fn press(path: &[&str]) -> Result<(), String> {
        let (menu, item) = find(path)?;
        if !item.isEnabled() {
            return Err(format!("{path:?} is disabled"));
        }
        let index = menu.indexOfItem(&item);
        menu.performActionForItemAtIndex(index);
        Ok(())
    }

    fn enabled(path: &[&str]) -> Result<bool, String> {
        Ok(find(path)?.1.isEnabled())
    }

    /// 단축키 표시: (글자, ⌘, ⇧, ⌥).
    fn key(path: &[&str]) -> Result<Keys, String> {
        let item = find(path)?.1;
        let mask = item.keyEquivalentModifierMask();
        Ok((
            item.keyEquivalent().to_string(),
            mask.contains(NSEventModifierFlags::Command),
            mask.contains(NSEventModifierFlags::Shift),
            mask.contains(NSEventModifierFlags::Option),
        ))
    }

    type Act = Box<dyn FnMut(&KatarinaApp) -> Result<(), String>>;
    type Until = Box<dyn Fn(&KatarinaApp) -> bool>;

    /// 한 단계: 무엇을 하고, 무엇이 될 때까지 기다리는지.
    struct Step {
        what: &'static str,
        act: Act,
        until: Until,
    }

    fn step(
        what: &'static str,
        act: impl FnMut(&KatarinaApp) -> Result<(), String> + 'static,
        until: impl Fn(&KatarinaApp) -> bool + 'static,
    ) -> Step {
        Step {
            what,
            act: Box::new(act),
            until: Box::new(until),
        }
    }

    fn expect(what: &str, ok: bool) -> Result<(), String> {
        if ok { Ok(()) } else { Err(what.to_string()) }
    }

    struct Check {
        app: KatarinaApp,
        steps: VecDeque<Step>,
        current: Option<(Step, Instant)>,
        /// 첫 단계 전에 앱이 자리 잡을 때까지 기다리는 프레임.
        warmup: u32,
        results: Results,
    }

    impl eframe::App for Check {
        fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
            eframe::App::ui(&mut self.app, ui, frame);
            ui.ctx().request_repaint();
            if self.warmup > 0 {
                self.warmup -= 1;
                return;
            }
            let mut results = self.results.lock().unwrap();
            if let Some((step, started)) = &self.current {
                if (step.until)(&self.app) {
                    results.push((step.what.to_string(), Ok(())));
                    self.current = None;
                } else if started.elapsed() > TIMEOUT {
                    results.push((step.what.to_string(), Err("timed out".into())));
                    drop(results);
                    self.abort();
                }
                return;
            }
            let Some(mut next) = self.steps.pop_front() else { return };
            match (next.act)(&self.app) {
                Ok(()) => self.current = Some((next, Instant::now())),
                Err(error) => {
                    results.push((next.what.to_string(), Err(error)));
                    drop(results);
                    self.abort();
                }
            }
        }

        fn on_exit(&mut self) {
            eframe::App::on_exit(&mut self.app);
        }
    }

    impl Check {
        /// 실패하면 결과를 출력하고, 앱이 띄운 프로세스를 정리한 뒤 바로 끝낸다
        /// (저장 확인 창 때문에 창이 닫히지 않을 수 있다).
        fn abort(&mut self) -> ! {
            report(&self.results.lock().unwrap());
            eframe::App::on_exit(&mut self.app);
            std::process::exit(1);
        }
    }

    /// 단계별 결과를 출력하고 실패 수를 돌려준다.
    fn report(results: &[(String, Result<(), String>)]) -> usize {
        let mut failed = 0;
        for (what, result) in results {
            match result {
                Ok(()) => println!("통과  {what}"),
                Err(error) => {
                    failed += 1;
                    println!("실패  {what}: {error}");
                }
            }
        }
        failed
    }

    pub fn run() -> i32 {
        let dir = tempfile::tempdir().expect("temp dir");
        let tools = kit::tools();
        let first = dir.path().join("해변.mp4");
        let second = dir.path().join("카페.mp4");
        kit::make_clip(&tools, &first, &ClipSpec::standard());
        kit::make_clip(
            &tools,
            &second,
            &ClipSpec {
                frames: 90,
                ..ClipSpec::standard()
            },
        );
        let project_file = dir.path().join("메뉴 확인.katarina");

        let imports: Rc<RefCell<VecDeque<PathBuf>>> = Rc::new(RefCell::new(VecDeque::from([first, second])));
        let services = Services {
            pick_import: Box::new({
                let imports = imports.clone();
                move || imports.borrow_mut().pop_front()
            }),
            pick_export_folder: Box::new(|_: &Path| None),
            pick_open_project: Box::new({
                let p = project_file.clone();
                move || Some(p.clone())
            }),
            pick_save_project: Box::new({
                let p = project_file.clone();
                move |_: &str| Some(p.clone())
            }),
            pick_lut: Box::new(|| None),
            pick_template: Box::new(|| None),
            pick_preset_import: Box::new(|| None),
            pick_preset_export: Box::new(|_: &str| None),
            pick_effect_presets: Box::new(Vec::new),
            pick_effect_preset_export: Box::new(|_: &str| None),
            pick_save_file: Box::new(|_: &str, _: &str, _: &str| None),
            pick_video: Box::new(|| None),
            templates: None,
            audio: AudioBackend::Disabled,
            // 녹음하지 않는다(장치는 녹음을 시작할 때에만 연다).
            audio_input: Box::new(katarina_media::DeviceInput::new()),
            export: ExportSettings::default(),
            export_folder: Some(dir.path().to_path_buf()),
            check_update: |_| katarina_app::UpdateStatus::Latest,
            install_update: |_, _| Err("no updates in tests".into()),
            update_interval: std::time::Duration::from_secs(3600),
            native_menu: true,
            // 사용자의 설정 파일은 건드리지 않는다.
            preferences: None,
            // 확인 중에 다른 앱을 열지 않는다.
            open_path: Box::new(|_: &Path| {}),
            // 사용자의 키체인은 건드리지 않는다. 키가 없으니 AI 요청도 나가지 않는다.
            keys: Arc::new(katarina_app::ai::MemoryKeys::default()),
            http: Arc::new(katarina_app::ai::curl::Curl),
            // 유튜브 로그인도 사용자의 키체인에 두지 않는다.
            youtube_secrets: Arc::new(katarina_app::youtube::MemorySecrets::default()),
            // 메뉴를 한국어 이름으로 찾는다(이 Mac의 언어와 상관없이).
            system_languages: || vec!["ko-KR".to_string()],
        };

        let saved = project_file.clone();
        let steps: VecDeque<Step> = VecDeque::from([
            step(
                "메뉴 막대에 Katarina·파일·편집·클립·시퀀스·보기·창·도움말이 있다",
                |_| {
                    for top in ["Katarina", "파일", "편집", "클립", "시퀀스", "보기", "창", "도움말"] {
                        find(&[top])?;
                    }
                    Ok(())
                },
                |_| true,
            ),
            step(
                "단축키: 저장 ⌘S, 다른 이름으로 저장 ⇧⌘S, 열기 ⌘O, 새 프로젝트 ⌥⌘N, 실행 취소 ⌘Z, 다시 실행 ⇧⌘Z, 가져오기 ⌘I",
                |_| {
                    let cmd = |c: &str| (c.to_string(), true, false, false);
                    let checks: [(&[&str], Keys); 7] = [
                        (&["파일", "저장"], cmd("s")),
                        (&["파일", "다른 이름으로 저장…"], ("s".into(), true, true, false)),
                        (&["파일", "프로젝트 열기…"], cmd("o")),
                        (&["파일", "새로 만들기", "프로젝트…"], ("n".into(), true, false, true)),
                        (&["편집", "실행 취소"], cmd("z")),
                        (&["편집", "다시 실행"], ("z".into(), true, true, false)),
                        (&["파일", "가져오기…"], cmd("i")),
                    ];
                    for (path, want) in checks {
                        let got = key(path)?;
                        let got = (got.0.to_lowercase(), got.1, got.2, got.3);
                        expect(&format!("{path:?}: {got:?} != {want:?}"), got == want)?;
                    }
                    // 수식 키 없는 단축키는 메뉴가 가로채지 않는다(입력란에 글자를 칠 수 있게).
                    expect("삽입 has no key equivalent", key(&["클립", "삽입"])?.0.is_empty())
                },
                |_| true,
            ),
            step(
                "빈 프로젝트에서는 실행 취소·삽입·덮어쓰기가 꺼져 있다",
                |_| {
                    expect("undo is off", !enabled(&["편집", "실행 취소"])?)?;
                    expect("insert is off", !enabled(&["클립", "삽입"])?)?;
                    expect("overwrite is off", !enabled(&["클립", "덮어쓰기"])?)
                },
                |_| true,
            ),
            step(
                "파일 ▸ 가져오기… (첫 영상: 시퀀스가 만들어진다)",
                |_| press(&["파일", "가져오기…"]),
                |app| app.project().duration() == 360,
            ),
            step(
                "파일 ▸ 가져오기… (두 번째 영상: 프로젝트에만 더해진다)",
                |_| press(&["파일", "가져오기…"]),
                |app| app.project().assets().len() == 2 && app.project().duration() == 360,
            ),
            step(
                "실행 취소와 삽입이 켜진다",
                |_| {
                    expect("undo is on", enabled(&["편집", "실행 취소"])?)?;
                    expect("insert is on", enabled(&["클립", "삽입"])?)
                },
                |_| true,
            ),
            step(
                "클립 ▸ 삽입 (재생 헤드 0에 90프레임)",
                |_| press(&["클립", "삽입"]),
                |app| app.project().duration() == 450,
            ),
            step(
                "편집 ▸ 실행 취소",
                |_| press(&["편집", "실행 취소"]),
                |app| app.project().duration() == 360,
            ),
            step(
                "편집 ▸ 다시 실행",
                |_| press(&["편집", "다시 실행"]),
                |app| app.project().duration() == 450,
            ),
            step(
                "클립 ▸ 덮어쓰기 (재생 헤드 90부터 90프레임)",
                |_| press(&["클립", "덮어쓰기"]),
                |app| {
                    app.project().history().last().is_some_and(|h| h.label == "덮어쓰기")
                        && app.project().duration() == 450
                },
            ),
            step(
                "파일 ▸ 저장 (파일이 생기고 '편집됨'이 사라진다)",
                |_| press(&["파일", "저장"]),
                move |app| {
                    saved.is_file() && app.project_path() == Some(saved.as_path()) && !app.title().contains("편집됨")
                },
            ),
            step(
                "파일 ▸ 새로 만들기 ▸ 프로젝트… (빈 프로젝트)",
                |_| press(&["파일", "새로 만들기", "프로젝트…"]),
                |app| app.project().assets().is_empty() && app.project_path().is_none(),
            ),
            step(
                "파일 ▸ 프로젝트 열기… (저장한 프로젝트가 그대로 열린다)",
                |_| press(&["파일", "프로젝트 열기…"]),
                |app| {
                    app.project().assets().len() == 2
                        && app.project().duration() == 450
                        && app.project().history().is_empty()
                        && app.title() == "메뉴 확인"
                },
            ),
            step(
                "Katarina ▸ Katarina 종료 (창이 닫힌다)",
                |_| press(&["Katarina", "Katarina 종료"]),
                |_| false,
            ),
        ]);

        let results: Results = Arc::default();
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_title("Katarina 메뉴 확인")
                .with_inner_size([1280.0, 820.0])
                .with_fullsize_content_view(true)
                .with_titlebar_shown(false)
                .with_title_shown(false),
            ..Default::default()
        };
        let shared = results.clone();
        let outcome = eframe::run_native(
            "Katarina 메뉴 확인",
            options,
            Box::new(move |cc| {
                Ok(Box::new(Check {
                    app: KatarinaApp::new(cc, services),
                    steps,
                    current: None,
                    warmup: 30,
                    results: shared,
                }))
            }),
        );

        let results = results.lock().unwrap();
        let failed = report(&results);
        // 종료 단계는 창이 닫혀 앱이 끝나면 통과다.
        let quit_reached = results.len() == 13 && failed == 0;
        if let Err(error) = outcome {
            println!("실패  앱 실행: {error}");
            return 1;
        }
        if quit_reached {
            println!("통과  Katarina ▸ Katarina 종료 (창이 닫혔다)");
            0
        } else {
            println!("실패  모든 단계를 마치지 못했다 ({}단계까지)", results.len());
            1
        }
    }
}
