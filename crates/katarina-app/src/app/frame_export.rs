//! 프레임 내보내기 대화상자(FilmCraft `crates/ui-egui/src/panels/frame_export.rs`).
//!
//! 소스·프로그램 모니터의 사진기 단추로 연다. 열 때 그 모니터의 지금 프레임을 잡고 재생을 멈춘다. 그 프레임을
//! 원래 크기(시퀀스 크기, 소스는 원본 크기)의 그림 파일 하나로 쓴다. 프로그램 모니터의 프레임에는 자막도
//! 새긴다. 같은 이름의 파일이 있으면 바꿀지 묻고, "바꾸기"를 골랐을 때만 바꾼다(Katarina의 다른 내보내기는
//! 언제나 덮어쓰지 않는다). 쓰는 동안에는 취소할 수 있다(파일은 남지 않고 대화상자로 돌아간다).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread::JoinHandle;

use eframe::egui::{self, ComboBox, RichText, Ui};
use katarina_core::{FrameRate, MediaKind, RenderPlan, SeqFrame};
use katarina_export::{ExportError, Still, StillFormat, export_still, transparent_plan};
use katarina_i18n::{t, tc, tf};

use super::{KatarinaApp, MessageKind};
use crate::monitor::MonitorKind;
use crate::text::{self, smpte};
use crate::theme;

/// 이름 칸 너비.
const LABEL_W: f32 = 70.0;

/// 대화상자의 입력과, 열 때 잡은 프레임.
pub(super) struct FrameDialog {
    target: MonitorKind,
    /// 잡은 프레임(그 모니터의 프레임 격자).
    frame: i64,
    rate: FrameRate,
    size: (u32, u32),
    /// 시퀀스 이름이나 원본 파일 이름.
    item: String,
    name: String,
    still: Still,
    folder: String,
    import: bool,
    /// 마지막으로 실패한 까닭(빨간 줄).
    error: Option<String>,
    /// 이미 있는 파일(바꿀지 묻는 중).
    exists: Option<PathBuf>,
    /// 쓰는 중이면 그 결과.
    pending: Option<Receiver<Result<PathBuf, ExportError>>>,
    /// 쓰는 중이면 그 취소 신호와 작업 스레드.
    writer: Option<(Arc<AtomicBool>, JoinHandle<()>)>,
}

/// 대화상자에서 누른 것.
enum Choice {
    Ok,
    /// 이미 있는 파일을 바꾼다.
    Replace,
    /// 이미 있는 파일을 두고 대화상자로 돌아간다.
    Keep,
    Cancel,
}

/// 파일 이름에 쓸 수 없는 글자(`/ \ : * ? " < > |`)를 `_`로 바꾼다(FilmCraft와 같다).
fn frame_file_name(name: &str) -> String {
    name.chars()
        .map(|c| if "/\\:*?\"<>|".contains(c) { '_' } else { c })
        .collect()
}

/// 고른 이름과 형식의 파일 경로: 이름 끝의 그림 확장자는 떼고 형식의 확장자를 붙인다.
fn frame_path(folder: &str, name: &str, format: StillFormat) -> PathBuf {
    let name = frame_file_name(name.trim());
    // 확장자는 ASCII라서 원래 이름에서 바로 비교한다(소문자로 바꾸면 길이가 달라지는 글자가 있다: K, Ω).
    let stem = name
        .rsplit_once('.')
        .filter(|(_, ext)| {
            ["png", "jpg", "jpeg", "tif", "tiff", "bmp"]
                .iter()
                .any(|e| ext.eq_ignore_ascii_case(e))
        })
        .map_or(name.as_str(), |(stem, _)| stem);
    Path::new(folder.trim()).join(format!("{stem}.{}", format.extension()))
}

impl KatarinaApp {
    /// `kind` 모니터의 지금 프레임으로 프레임 내보내기를 연다. 보일 그림이 없으면 열지 않는다.
    pub(super) fn open_frame_export(&mut self, kind: MonitorKind) {
        self.pause();
        self.pause_source();
        let (frame, rate, size, item, name) = match kind {
            MonitorKind::Program => {
                let Some(sequence) = self.project.sequence().filter(|s| s.duration() > 0) else {
                    return;
                };
                let output = sequence.output();
                (
                    self.project.playhead().0.clamp(0, sequence.duration() - 1),
                    sequence.frame_rate(),
                    (output.width, output.height),
                    sequence.name.clone(),
                    sequence.name.clone(),
                )
            }
            MonitorKind::Source => {
                let Some(source) = &self.source else { return };
                let (Some(size), Some(asset)) = (source.picture, self.project.asset(source.asset)) else {
                    return;
                };
                let name = match asset.info.kind {
                    MediaKind::Sequence => asset.name(),
                    _ => asset
                        .info
                        .path
                        .file_stem()
                        .map_or_else(|| asset.name(), |s| s.to_string_lossy().into_owned()),
                };
                (
                    source.position().clamp(0, source.total - 1),
                    source.rate,
                    size,
                    asset.name(),
                    name,
                )
            }
        };
        // 이번 실행에서 마지막으로 쓴 폴더, 없으면 프로젝트 폴더, 없으면 내보내기의 기본 폴더(동영상 폴더, 없으면
        // 홈 폴더).
        let folder = self
            .frame_folder
            .clone()
            .or_else(|| {
                self.project_path
                    .as_ref()
                    .and_then(|p| p.parent())
                    .map(Path::to_path_buf)
            })
            .or_else(|| self.services.export_folder.clone())
            .unwrap_or_default();
        self.frame_dialog = Some(FrameDialog {
            target: kind,
            frame,
            rate,
            size,
            item,
            name: frame_file_name(&name),
            still: Still::default(),
            folder: folder.display().to_string(),
            import: false,
            error: None,
            exists: None,
            pending: None,
            writer: None,
        });
    }

    /// 창을 닫을 때: 쓰던 프레임을 멈추고 FFmpeg가 끝날 때까지 기다린다.
    pub(super) fn stop_frame_export(&mut self) {
        if let Some((cancel, thread)) = self.frame_dialog.as_mut().and_then(|d| d.writer.take()) {
            cancel.store(true, Ordering::Release);
            let _ = thread.join();
        }
    }

    /// 잡은 프레임 하나의 계획과 얹을 자막(번인 그림 폴더와 함께).
    fn frame_plan(&self, d: &FrameDialog) -> Result<(RenderPlan, Option<(PathBuf, katarina_export::Overlay)>), String> {
        let empty = || t!("내보낼 프레임이 없습니다.").to_string();
        let at = SeqFrame(d.frame);
        match d.target {
            MonitorKind::Program => {
                let sequence = self.project.sequence().ok_or_else(empty)?;
                let mut plan = self.project.render_plan().map_err(|_| empty())?;
                // 알파를 담는 형식이면 클립이 없는 곳은 투명하다(FilmCraft와 같다).
                if d.still.keeps_alpha() {
                    plan = transparent_plan(sequence, &plan).map_err(|_| empty())?;
                }
                let captions = self
                    .burn_captions(at, SeqFrame(at.0 + 1))
                    .map_err(|e| tf!("자막을 그리지 못했습니다: {e}", e))?;
                Ok((plan.slice(at, SeqFrame(at.0 + 1)), captions))
            }
            MonitorKind::Source => {
                let source = self.source.as_ref().ok_or_else(empty)?;
                let asset = self.project.asset(source.asset).ok_or_else(empty)?;
                let plan = match asset.info.kind {
                    MediaKind::Sequence => self.project.sequence_plan(asset.id).map_err(|_| empty())?,
                    _ => RenderPlan::source(asset, source.rate),
                };
                Ok((plan.slice(at, SeqFrame(at.0 + 1)), None))
            }
        }
    }

    /// 확인: 이미 있는 파일이면(`replace`가 아니면) 묻고, 아니면 작업 스레드에서 쓰기 시작한다.
    fn write_frame(&mut self, mut d: FrameDialog, replace: bool) -> FrameDialog {
        let path = frame_path(&d.folder, &d.name, d.still.format);
        if !replace && std::fs::symlink_metadata(&path).is_ok() {
            d.exists = Some(path);
            return d;
        }
        d.exists = None;
        let tools = match self.tools.clone() {
            Ok(tools) => tools,
            Err(error) => {
                d.error = Some(text::tool_error(&error));
                return d;
            }
        };
        let (plan, captions) = match self.frame_plan(&d) {
            Ok(found) => found,
            Err(error) => {
                d.error = Some(error);
                return d;
            }
        };
        self.frame_folder = Some(PathBuf::from(d.folder.trim()));
        let (tx, rx) = mpsc::channel();
        let (ctx, still) = (self.ctx.clone(), d.still);
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let thread = std::thread::spawn(move || {
            let (burned, overlay) = captions.unzip();
            let result = export_still(&tools, &plan, still, overlay, &path, replace, &worker_cancel);
            if let Some(dir) = burned {
                let _ = std::fs::remove_dir_all(dir);
            }
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        d.error = None;
        d.pending = Some(rx);
        d.writer = Some((cancel, thread));
        d
    }

    /// 다 쓴 결과를 받는다: 성공하면 닫고 알린다(고르면 프로젝트로 가져온다). 실패하면 까닭을 보인다.
    fn frame_written(&mut self, mut d: FrameDialog, result: Result<PathBuf, ExportError>) -> Option<FrameDialog> {
        d.pending = None;
        d.writer = None;
        match result {
            Ok(path) => {
                let done = tf!("프레임을 내보냈습니다: {path}", path = path.display());
                self.say(MessageKind::Success, done.clone());
                if d.import && !self.probe_import(path, Some(done)) {
                    self.say(
                        MessageKind::Error,
                        t!("프레임을 내보냈지만 다른 파일을 가져오는 중이라 프로젝트로 가져오지 못했습니다."),
                    );
                }
                None
            }
            // 취소했다: 대화상자로 돌아간다.
            Err(ExportError::Cancelled) => Some(d),
            // 쓰는 사이에 같은 이름의 파일이 생겼다.
            Err(ExportError::DestinationExists(path)) => {
                d.exists = Some(path);
                Some(d)
            }
            Err(error) => {
                d.error = Some(text::export_error(&error));
                Some(d)
            }
        }
    }

    pub(super) fn frame_export_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.frame_dialog.take() else {
            return;
        };
        if let Some(result) = d.pending.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.frame_dialog = self.frame_written(d, result);
            return;
        }
        let writing = d.pending.is_some();
        let mut done = None;
        let mut browse = false;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("frame-export"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.label(
                    RichText::new(t!("프레임 내보내기"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                ui.add_enabled_ui(!writing && d.exists.is_none(), |ui| {
                    fields(ui, &mut d, &mut browse);
                });
                if let Some(error) = &d.error {
                    ui.add_space(4.0);
                    ui.label(RichText::new(error).size(11.5).color(theme::DANGER));
                }
                // 어느 모니터의 무엇인지와 프레임 시각.
                ui.add_space(6.0);
                let monitor = match d.target {
                    MonitorKind::Program => t!("프로그램"),
                    MonitorKind::Source => t!("소스"),
                };
                let dim = |text: String| RichText::new(text).size(11.0).color(theme::text_dim());
                ui.label(dim(format!("{monitor} — {} × {}", d.size.0, d.size.1)));
                ui.add(egui::Label::new(dim(d.item.clone())).truncate());
                ui.label(dim(tf!("프레임 시간: {time}", time = smpte(d.frame, d.rate))));
                // 확인·취소는 오른쪽 끝에서 아래쪽 남은 자리를 모두 차지하므로 맨 끝에 둔다.
                if let Some(path) = &d.exists {
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(tf!("이미 있는 파일입니다: {path}", path = path.display()))
                                .size(11.5)
                                .color(theme::WARNING),
                        )
                        .wrap(),
                    );
                    ui.horizontal(|ui| {
                        if ui.button(t!("바꾸기")).clicked() {
                            done = Some(Choice::Replace);
                        }
                        if ui.button(t!("기존 파일 유지")).clicked() {
                            done = Some(Choice::Keep);
                        }
                    });
                } else if writing {
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new(t!("내보내는 중…")).color(theme::text_dim()));
                        if ui.button(t!("취소")).clicked()
                            && let Some((cancel, _)) = &d.writer
                        {
                            cancel.store(true, Ordering::Release);
                        }
                    });
                } else {
                    let ready = !d.name.trim().is_empty() && !d.folder.trim().is_empty();
                    if let Some(ok) = super::tracks_dialog::buttons(ui, ready) {
                        done = Some(if ok { Choice::Ok } else { Choice::Cancel });
                    }
                }
            });
        if browse && let Some(folder) = (self.services.pick_export_folder)(Path::new(d.folder.trim())) {
            d.folder = folder.display().to_string();
        }
        // Esc나 바깥 누르기는 취소다(쓰는 중에는 기다린다).
        if modal.should_close() && !writing {
            done = Some(Choice::Cancel);
        }
        self.frame_dialog = match done {
            Some(Choice::Ok) => Some(self.write_frame(d, false)),
            Some(Choice::Replace) => Some(self.write_frame(d, true)),
            Some(Choice::Keep) => {
                d.exists = None;
                Some(d)
            }
            Some(Choice::Cancel) => None,
            None => Some(d),
        };
    }

    /// 프레임 내보내기 대화상자가 열려 있는지.
    pub fn is_exporting_frame(&self) -> bool {
        self.frame_dialog.is_some()
    }
}

/// 이름, 형식, 비트 심도, 위치(찾아보기…), 프로젝트로 가져오기.
fn fields(ui: &mut Ui, d: &mut FrameDialog, browse: &mut bool) {
    let row = |ui: &mut Ui, name: &str, add: &mut dyn FnMut(&mut Ui)| {
        ui.horizontal(|ui| {
            super::panels::cell(ui, LABEL_W, RichText::new(name).color(theme::text_dim()));
            add(ui);
        });
    };
    row(ui, t!("이름:"), &mut |ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(f32::INFINITY));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("이름")));
    });
    row(ui, t!("형식:"), &mut |ui| {
        let r = ComboBox::from_id_salt("frame-format")
            .selected_text(d.still.format.label())
            .show_ui(ui, |ui| {
                for format in StillFormat::ALL {
                    ui.selectable_value(&mut d.still.format, format, format.label());
                }
            })
            .response;
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("형식")));
    });
    // JPEG·BMP는 8비트만 쓴다.
    if !d.still.format.allows_16_bit() {
        d.still.sixteen_bit = false;
    }
    row(ui, t!("비트 심도:"), &mut |ui| {
        let label = |sixteen: bool| if sixteen { t!("16비트") } else { t!("8비트") };
        let deep = d.still.format.allows_16_bit();
        let r = ComboBox::from_id_salt("frame-depth")
            .selected_text(label(d.still.sixteen_bit))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut d.still.sixteen_bit, false, label(false));
                ui.add_enabled_ui(deep, |ui| {
                    ui.selectable_value(&mut d.still.sixteen_bit, true, label(true))
                        .on_disabled_hover_text(t!("16비트는 PNG와 TIFF만 씁니다"));
                });
            })
            .response;
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("비트 심도")));
    });
    row(ui, tc!("location", "위치:"), &mut |ui| {
        *browse |= ui.button(t!("찾아보기…")).clicked();
        let r = ui.add(egui::TextEdit::singleline(&mut d.folder).desired_width(f32::INFINITY));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("위치")));
    });
    row(ui, "", &mut |ui| {
        ui.checkbox(&mut d.import, t!("프로젝트로 가져오기"));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_lose_forbidden_characters_and_get_the_format_extension() {
        assert_eq!(frame_file_name("a/b\\c:d*e?f\"g<h>i|j"), "a_b_c_d_e_f_g_h_i_j");
        let at = |name: &str, format| frame_path("/폴더", name, format);
        assert_eq!(at("시퀀스 01", StillFormat::Png), Path::new("/폴더/시퀀스 01.png"));
        assert_eq!(at("장면.PNG", StillFormat::Tiff), Path::new("/폴더/장면.tiff"));
        assert_eq!(at("장면.jpeg", StillFormat::Jpeg), Path::new("/폴더/장면.jpg"));
        assert_eq!(at("v1.2", StillFormat::Bmp), Path::new("/폴더/v1.2.bmp"));
        // 소문자로 바꾸면 길이가 달라지는 글자(켈빈 기호 K, 옴 기호 Ω)가 있어도 이름이 그대로다.
        assert_eq!(
            at("\u{212A}장면.png", StillFormat::Png),
            Path::new("/폴더/\u{212A}장면.png")
        );
        assert_eq!(at("\u{2126}", StillFormat::Jpeg), Path::new("/폴더/\u{2126}.jpg"));
        assert_eq!(
            at("\u{2126}\u{2126}.TIF", StillFormat::Png),
            Path::new("/폴더/\u{2126}\u{2126}.png")
        );
    }
}
