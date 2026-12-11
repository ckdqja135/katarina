//! 파일 ▸ 내보내기의 EDL…, Avid Log Exchange…, 타임라인 문서(OTIO, Final Cut Pro XML, FCPXML), 자막…(FilmCraft
//! `ui/app/files.rs`, `ui/panels/caption_export.rs`).
//!
//! 저장할 곳을 물은 뒤 쓴다. 취소하면 아무것도 쓰지 않는다. 다른 내보내기처럼 이미 있는 파일은 덮어쓰지 않는다.
//! 성공하면 "{경로} 내보냄"을 알리고, 쓰면서 생긴 경고(빠진 트랙 같은 것)도 함께 보인다.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use eframe::egui::{self, ComboBox, Key, RichText};
use katarina_core::exchange::{Format, Timeline};
use katarina_i18n::{t, tf};

use super::export_page::SidecarFormat;
use super::{KatarinaApp, MessageKind};
use crate::interchange::{loggable, write_ale, write_edl, write_marker_csv};
use crate::theme;

/// 자막 내보내기 설정 대화상자의 입력.
pub(super) struct CaptionDialog {
    format: SidecarFormat,
    /// 고른 자막 트랙(C1부터).
    track: usize,
}

/// 파일 이름 줄기: 시퀀스(없으면 프로젝트) 이름에서 `/`, `\`, 제어 문자를 `-`로. 비면 "제목 없음".
pub(super) fn stem(name: &str) -> String {
    let stem: String = name
        .chars()
        .map(|c| {
            if c == '/' || c == '\\' || c.is_control() {
                '-'
            } else {
                c
            }
        })
        .collect();
    let stem = stem.trim();
    if stem.is_empty() {
        t!("제목 없음").into()
    } else {
        stem.into()
    }
}

/// 새 파일로만 쓴다(있으면 실패하고 그 파일은 건드리지 않는다).
pub(super) fn write_new(path: &Path, data: impl AsRef<[u8]>) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => tf!(
                "같은 이름의 파일이 이미 있어 덮어쓰지 않았습니다. 다른 이름을 선택하세요: {name}",
                name = path.file_name().unwrap_or_default().to_string_lossy()
            ),
            _ => tf!("파일을 쓸 수 없습니다: {e}", e),
        })?;
    file.write_all(data.as_ref())
        .map_err(|e| tf!("파일을 쓸 수 없습니다: {e}", e))
}

impl KatarinaApp {
    /// 프로젝트 이름(저장한 파일 이름, 없으면 "제목 없음").
    fn project_name(&self) -> String {
        self.project_path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map_or_else(|| t!("제목 없음").to_string(), |s| s.to_string_lossy().into_owned())
    }

    /// 저장할 곳을 물어 `text`를 새 파일로 쓰고 알린다. 취소하면 아무것도 하지 않는다.
    fn save_text(&mut self, filter: &str, ext: &str, name: &str, text: impl FnOnce(&Path) -> (String, Vec<String>)) {
        self.pause();
        let Some(path) = (self.services.pick_save_file)(filter, ext, name) else {
            return;
        };
        let (text, warnings) = text(&path);
        match write_new(&path, &text) {
            Ok(()) => {
                let mut done = tf!("{path} 내보냄", path = path.display());
                if !warnings.is_empty() {
                    done.push_str(&tf!(
                        " · 경고 {n}개: {list}",
                        n = warnings.len(),
                        list = warnings.join(" ")
                    ));
                }
                self.say(MessageKind::Success, done);
            }
            Err(error) => self.say(MessageKind::Error, error),
        }
    }

    /// 파일 ▸ 내보내기 ▸ EDL…: 지금 시퀀스의 CMX 3600 EDL.
    pub(super) fn export_edl(&mut self) {
        let Some(sequence) = self.project.sequence() else {
            return;
        };
        let (sequence, assets) = (sequence.clone(), self.project.assets().to_vec());
        let name = format!("{}.edl", stem(&sequence.name));
        self.save_text("EDL", "edl", &name, |path| {
            write_edl(&sequence, &assets, path.parent().unwrap_or(Path::new("")))
        });
    }

    /// 파일 ▸ 내보내기 ▸ OpenTimelineIO…, Final Cut Pro XML…, FCPXML…: 지금 시퀀스의 타임라인 문서. 형식이 담지
    /// 못한 것(효과, 그래픽 같은)은 경고로 알린다.
    pub(super) fn export_timeline(&mut self, format: Format) {
        let Some(sequence) = self.project.sequence() else {
            return;
        };
        let (timeline, mut warnings) = Timeline::from_sequence(sequence, self.project.assets());
        warnings.extend(format.losses(&timeline));
        let name = format!("{}.{}", stem(&sequence.name), format.extension());
        let text = format.write(&timeline);
        self.save_text(format.name(), format.extension(), &name, |_| (text, warnings));
    }

    /// 마커 ▸ 마커를 CSV로 내보내기…: 지금 시퀀스의 시퀀스 마커 보고서. 파일 이름은 시퀀스 이름이다.
    pub(super) fn export_markers_csv(&mut self) {
        let Some(sequence) = self.project.sequence() else {
            return;
        };
        let name = format!("{}.csv", stem(&sequence.name));
        match write_marker_csv(sequence) {
            Ok(text) => self.save_text(t!("마커 보고서 (CSV)"), "csv", &name, |_| (text, Vec::new())),
            Err(error) => self.say(MessageKind::Error, error),
        }
    }

    /// 파일 ▸ 내보내기 ▸ Avid Log Exchange…: 프로젝트 패널에서 고른 클립, 없으면 모든 클립의 기록.
    pub(super) fn export_ale(&mut self) {
        let assets = self.project.assets();
        let chosen: Vec<_> = self
            .chosen_assets
            .iter()
            .filter_map(|id| assets.iter().find(|a| a.id == *id))
            .filter(|a| loggable(a))
            .collect();
        let items = if chosen.is_empty() {
            assets.iter().collect()
        } else {
            chosen
        };
        let Some(text) = write_ale(&items) else {
            self.say(MessageKind::Error, t!("기록할 수 있는 클립이 없습니다."));
            return;
        };
        let name = format!("{}.ale", stem(&self.project_name()));
        self.save_text("Avid Log Exchange", "ale", &name, |_| (text, Vec::new()));
    }

    /// 파일 ▸ 내보내기 ▸ 자막…: 형식과 자막 트랙을 고르는 대화상자를 연다(형식은 지난번 것).
    pub(super) fn open_caption_export(&mut self) {
        if self.project.sequence().is_some_and(|s| !s.caption_tracks().is_empty()) {
            self.caption_dialog = Some(CaptionDialog {
                format: self.caption_format,
                track: 0,
            });
        }
    }

    pub(super) fn caption_export_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.caption_dialog.take() else {
            return;
        };
        let Some(sequence) = self.project.sequence() else {
            return;
        };
        let names: Vec<String> = sequence.caption_tracks().iter().map(|t| t.name.clone()).collect();
        d.track = d.track.min(names.len().saturating_sub(1));
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("caption-export"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(340.0);
                ui.label(
                    RichText::new(t!("자막 내보내기 설정"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    super::panels::cell(ui, 70.0, RichText::new(t!("파일 형식")).color(theme::text_dim()));
                    let r = ComboBox::from_id_salt("caption-export-format")
                        .selected_text(d.format.name())
                        .show_ui(ui, |ui| {
                            for format in [SidecarFormat::Srt, SidecarFormat::Vtt] {
                                ui.selectable_value(&mut d.format, format, format.name());
                            }
                        })
                        .response;
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("파일 형식")));
                });
                ui.horizontal(|ui| {
                    super::panels::cell(ui, 70.0, RichText::new(t!("자막 트랙")).color(theme::text_dim()));
                    let r = ComboBox::from_id_salt("caption-export-track")
                        .selected_text(names.get(d.track).cloned().unwrap_or_default())
                        .show_ui(ui, |ui| {
                            for (k, name) in names.iter().enumerate() {
                                ui.selectable_value(&mut d.track, k, name);
                            }
                        })
                        .response;
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("자막 트랙")));
                });
                if let Some(ok) = super::tracks_dialog::buttons(ui, !names.is_empty()) {
                    done = Some(ok);
                }
            });
        if ctx.input(|i| i.key_pressed(Key::Enter)) && !ctx.egui_wants_keyboard_input() {
            done = Some(true);
        }
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            None => self.caption_dialog = Some(d),
            Some(false) => {}
            Some(true) => {
                self.caption_format = d.format;
                let (Some(track), rate) = (sequence.caption_tracks().get(d.track).cloned(), sequence.frame_rate())
                else {
                    return;
                };
                let ext = d.format.extension();
                let name = format!("{}.{ext}", stem(&sequence.name));
                let text = match d.format {
                    SidecarFormat::Srt => katarina_core::write_srt(&track, rate),
                    SidecarFormat::Vtt => katarina_core::write_vtt_range(
                        &track,
                        rate,
                        katarina_core::SeqFrame(0),
                        katarina_core::SeqFrame(i64::MAX),
                    ),
                };
                self.save_text(t!("자막"), ext, &name, |_| (text, Vec::new()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_and_new_files() {
        assert_eq!(stem("편집/최종\\본\n"), "편집-최종-본-");
        assert_eq!(stem("  "), "제목 없음");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.edl");
        assert_eq!(write_new(&path, "first"), Ok(()));
        assert!(write_new(&path, "second").unwrap_err().contains("덮어쓰지 않았습니다"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "first");
    }
}
