//! 도움말 ▸ 시스템 호환성 보고서…와 로그 파일 표시…(FilmCraft `crates/ui-egui/src/panels/menu_dialogs.rs`의
//! `system_report`·`write_session_log`, MIT/Apache-2.0). 보고서는 앱 버전, 운영체제, CPU, FFmpeg와 내보내기
//! 형식을 보여 주고, 로그는 그 보고서와 이번 작업 내역을 설정 폴더의 Logs에 써서 그 폴더를 연다.

use eframe::egui::{self, RichText};
use katarina_i18n::{t, tf};

use super::{KatarinaApp, MessageKind};
use crate::theme;

impl KatarinaApp {
    /// 보고서의 줄들: 앱, 점검(✔ 또는 ⚠), 내보내기 형식.
    fn system_report(&self) -> Vec<String> {
        let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
        let check = |ok: bool, name: &str, detail: String| format!("{} {name}: {detail}", if ok { "✔" } else { "⚠" });
        let ffmpeg = match &self.tools {
            Ok(tools) => check(true, "FFmpeg", tools.ffmpeg.display().to_string()),
            Err(error) => check(false, "FFmpeg", crate::text::tool_error(error)),
        };
        let formats: Vec<String> = katarina_export::Format::ALL
            .iter()
            .map(|f| {
                let missing = matches!(&self.encoders, Some(Ok(e)) if !e.has(f.encoder()));
                format!("{}{}", f.label(), if missing { t!(" (사용 불가)") } else { "" })
            })
            .collect();
        vec![
            format!("Katarina {}", env!("CARGO_PKG_VERSION")),
            check(
                true,
                t!("운영체제"),
                format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH),
            ),
            check(
                cpus >= 4,
                "CPU",
                tf!(
                    "하드웨어 스레드 {cpus}개{note}",
                    cpus,
                    note = if cpus < 4 {
                        t!(" — 1080p 재생에는 4개 이상을 권장합니다")
                    } else {
                        ""
                    }
                ),
            ),
            ffmpeg,
            tf!("내보내기 형식: {formats}", formats = formats.join(", ")),
        ]
    }

    pub(super) fn open_system_report(&mut self) {
        self.report = Some(self.system_report());
    }

    pub(super) fn system_report_dialog(&mut self, ctx: &egui::Context) {
        let Some(lines) = &self.report else { return };
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("system report"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(
                    RichText::new(t!("시스템 호환성 보고서"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                for (i, line) in lines.iter().enumerate() {
                    let text = RichText::new(line).color(theme::text());
                    ui.label(if i == 0 { text.strong() } else { text });
                    if i + 2 == lines.len() {
                        ui.separator();
                    }
                }
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    close = ui.button(t!("닫기")).clicked();
                });
            });
        if close || modal.should_close() {
            self.report = None;
        }
    }

    /// 로그를 쓰는 폴더: 설정 파일 옆의 Logs(설정 파일이 없으면 임시 폴더).
    fn logs_dir(&self) -> std::path::PathBuf {
        match self.services.preferences.as_ref().and_then(|p| p.parent()) {
            Some(dir) => dir.join("Logs"),
            None => std::env::temp_dir().join("Katarina Logs"),
        }
    }

    /// 이번 세션의 로그(보고서와 작업 내역)를 쓰고 그 폴더를 연다.
    pub(super) fn reveal_log_files(&mut self) {
        let dir = self.logs_dir();
        let path = dir.join(format!("session-{}.log", std::process::id()));
        let mut text = self.system_report().join("\n");
        text.push_str(t!("\n\n작업 내역:\n"));
        for entry in self.project.history() {
            text.push_str(entry.label);
            text.push_str(if entry.applied { "\n" } else { t!(" (되돌림)\n") });
        }
        match std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, text)) {
            Ok(()) => {
                (self.services.open_path)(&dir);
                self.say(
                    MessageKind::Info,
                    tf!("로그를 저장했습니다: {path}", path = path.display()),
                );
            }
            Err(error) => self.say(MessageKind::Error, tf!("로그를 쓸 수 없습니다: {error}", error)),
        }
    }
}
