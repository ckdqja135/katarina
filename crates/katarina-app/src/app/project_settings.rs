//! 파일 ▸ 프로젝트 설정 ▸ 일반…·스크래치 디스크…와 수집 설정(FilmCraft `crates/ui-egui/src/panels/menu_dialogs.rs`의
//! `project.settings` 창, `crates/engine/src/project_tools.rs`의 `trusted_scratch`·`scratch_paths`, MIT/Apache-2.0).
//!
//! 창은 세 탭(일반, 스크래치 디스크, 수집 설정)이고 확인하면 되돌릴 수 있는 편집 하나로 바뀐다. 프로젝트 파일은
//! 다른 컴퓨터에서 올 수 있으므로, 거기 적힌 폴더는 이 컴퓨터에서 이 창으로 고른 폴더이거나 프로젝트 폴더 안일
//! 때만 쓴다([`trusted_scratch`]). 그렇지 않으면 원래 자리를 쓴다.
//!
//! ```text
//!  프로젝트 파일: scratch.videoPreviews = "/Volumes/Fast/Previews"
//!        │ 이 컴퓨터가 고른 폴더(설정 파일의 scratch_folders)이거나 프로젝트 폴더 안?
//!        ├─ 예 ──▶ /Volumes/Fast/Previews/<프로젝트 이름>
//!        └─ 아니오 ▶ 프로젝트 옆 Katarina Previews/<프로젝트 이름>
//! ```

use std::path::{Component, Path, PathBuf};

use eframe::egui::{self, DragValue, RichText};
use katarina_core::{CaptureFormat, EditCommand, IngestAction, ProjectSettings, TimeDisplay};
use katarina_i18n::{t, tf};

use super::KatarinaApp;
use crate::theme;

/// 창의 탭.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tab {
    General,
    Scratch,
    Ingest,
}

/// 프로젝트 설정 창의 입력.
pub(super) struct Draft {
    tab: Tab,
    settings: ProjectSettings,
}

/// 스크래치 디스크 하나.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Disk {
    Captured,
    VideoPreviews,
    AudioPreviews,
    AutoSave,
}

impl Disk {
    const ALL: [Disk; 4] = [Disk::Captured, Disk::VideoPreviews, Disk::AudioPreviews, Disk::AutoSave];

    fn label(self) -> &'static str {
        match self {
            Disk::Captured => t!("캡처 및 생성:"),
            Disk::VideoPreviews => t!("비디오 미리 보기:"),
            Disk::AudioPreviews => t!("오디오 미리 보기:"),
            Disk::AutoSave => t!("프로젝트 자동 저장:"),
        }
    }

    fn slot(self, s: &mut ProjectSettings) -> &mut Option<String> {
        match self {
            Disk::Captured => &mut s.scratch.captured,
            Disk::VideoPreviews => &mut s.scratch.video_previews,
            Disk::AudioPreviews => &mut s.scratch.audio_previews,
            Disk::AutoSave => &mut s.scratch.auto_save,
        }
    }
}

fn display_label(d: TimeDisplay) -> &'static str {
    match d {
        TimeDisplay::Timecode => t!("타임코드"),
        TimeDisplay::Feet16 => t!("피트 + 프레임 16mm"),
        TimeDisplay::Feet35 => t!("피트 + 프레임 35mm"),
        TimeDisplay::Frames => t!("프레임"),
    }
}

pub(super) fn action_label(a: IngestAction) -> &'static str {
    match a {
        IngestAction::Copy => t!("복사"),
        IngestAction::Transcode => t!("트랜스코딩"),
        IngestAction::CreateProxies => t!("프록시 만들기"),
        IngestAction::CopyAndCreateProxies => t!("복사 후 프록시 만들기"),
    }
}

/// 다른 컴퓨터나 장치를 가리키는 경로(네트워크 주소, Windows의 `\\서버\공유`·`\\?\`·`\\.\`)는 쓰지 않는다.
fn refused(dir: &str) -> bool {
    dir.contains("://") || dir.starts_with("\\\\") || dir.starts_with("//")
}

/// 프로젝트 파일에 적힌 스크래치 디스크 폴더 `dir`을 쓸 수 있으면 그 경로: 이 컴퓨터에서 고른 폴더(`chosen`, 설정
/// 파일에 남는다)이거나 프로젝트 폴더 안(링크를 따라가도)이다. 상대 경로는 프로젝트 폴더 기준이다. 그 밖의 폴더와
/// 다른 컴퓨터의 경로는 `None`(원래 자리를 쓴다). FilmCraft `trusted_scratch`와 같다.
pub(super) fn trusted_scratch(dir: Option<&str>, project: Option<&Path>, chosen: &[String]) -> Option<PathBuf> {
    let dir = dir.map(str::trim).filter(|d| !d.is_empty())?;
    if refused(dir) {
        return None;
    }
    let path = PathBuf::from(dir);
    let resolved = if path.is_absolute() {
        path
    } else {
        std::path::absolute(project?).ok()?.parent()?.join(path)
    };
    if chosen.iter().any(|c| c == dir) {
        return Some(resolved);
    }
    let project = std::path::absolute(project?).ok()?;
    let root = project.parent().filter(|r| !r.as_os_str().is_empty())?;
    inside(&resolved, root).then_some(resolved)
}

/// `dir`이 `root` 안에 있는지. 있는 부분의 링크를 따라간 뒤에도 그래야 한다.
fn inside(dir: &Path, root: &Path) -> bool {
    if !dir.starts_with(root)
        || dir
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return false;
    }
    let mut existing = dir;
    while existing.symlink_metadata().is_err() {
        let Some(up) = existing.parent() else {
            return false;
        };
        existing = up;
    }
    match (std::fs::canonicalize(existing), std::fs::canonicalize(root)) {
        (Ok(real), Ok(real_root)) => real.starts_with(real_root),
        _ => false,
    }
}

impl KatarinaApp {
    /// 프로젝트 설정의 폴더를 쓸 수 있으면 그 경로([`trusted_scratch`]).
    pub(super) fn trusted_folder(&self, dir: Option<&str>) -> Option<PathBuf> {
        trusted_scratch(dir, self.project_path.as_deref(), &self.prefs.scratch_folders)
    }

    /// 스크래치 디스크 ▸ 캡처 및 생성(보이스오버 녹음, 대상이 없는 프록시). 정하지 않았거나 쓸 수 없으면 `None`.
    pub(super) fn captured_folder(&self) -> Option<PathBuf> {
        self.trusted_folder(self.project.settings().scratch.captured.as_deref())
    }

    /// 스크래치 디스크 ▸ 프로젝트 자동 저장. 정하지 않았거나 쓸 수 없으면 `None`(프로젝트 옆 `Auto-Save`).
    pub(super) fn auto_save_folder(&self) -> Option<PathBuf> {
        self.trusted_folder(self.project.settings().scratch.auto_save.as_deref())
    }

    /// 파일 ▸ 프로젝트 설정 창을 그 탭으로 연다.
    pub(super) fn open_project_settings(&mut self, tab: Tab) {
        self.project_settings = Some(Draft {
            tab,
            settings: self.project.settings().clone(),
        });
    }

    /// 스크래치 디스크 하나가 지금 가리키는 곳(창의 "경로:").
    fn disk_path(&self, disk: Disk, settings: &ProjectSettings) -> String {
        let mut s = settings.clone();
        let dir = disk.slot(&mut s).clone();
        // 창에서 고친 값은 확인하면 이 컴퓨터가 고른 것이 된다.
        let trusted = trusted_scratch(
            dir.as_deref(),
            self.project_path.as_deref(),
            &self.prefs.scratch_folders,
        )
        .or_else(|| dir.as_deref().filter(|d| !refused(d)).map(PathBuf::from));
        let same = || {
            self.project_path.as_deref().and_then(Path::parent).map_or_else(
                || t!("(프로젝트를 저장할 때까지 데이터 폴더)").to_string(),
                |d| d.display().to_string(),
            )
        };
        match disk {
            Disk::VideoPreviews => match trusted {
                Some(d) => {
                    let stem = self
                        .project_path
                        .as_deref()
                        .and_then(Path::file_stem)
                        .map_or_else(|| t!("제목 없음").to_string(), |s| s.to_string_lossy().into_owned());
                    d.join(stem).display().to_string()
                }
                None => self.render_files_dir().display().to_string(),
            },
            Disk::AutoSave => match (trusted, &self.project_path) {
                (Some(d), _) => d.display().to_string(),
                (None, Some(path)) => crate::autosave::names::auto_save_dir(path).display().to_string(),
                (None, None) => same(),
            },
            _ => trusted.map_or_else(same, |d| d.display().to_string()),
        }
    }

    pub(super) fn project_settings_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.project_settings.take() else {
            return;
        };
        let name = self
            .project_path
            .as_deref()
            .and_then(Path::file_name)
            .map_or_else(|| t!("제목 없음").to_string(), |n| n.to_string_lossy().into_owned());
        let paths: Vec<String> = Disk::ALL.iter().map(|d| self.disk_path(*d, &draft.settings)).collect();
        let mut done = None;
        let mut browse: Option<Option<Disk>> = None;
        let modal = egui::Modal::new(egui::Id::unique("project-settings"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(560.0);
                ui.label(
                    RichText::new(t!("프로젝트 설정"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.label(RichText::new(tf!("프로젝트: {name}", name)).color(theme::text_dim()));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    for (tab, label) in [
                        (Tab::General, t!("일반")),
                        (Tab::Scratch, t!("스크래치 디스크")),
                        (Tab::Ingest, t!("수집 설정")),
                    ] {
                        ui.selectable_value(&mut draft.tab, tab, label);
                    }
                });
                ui.separator();
                let s = &mut draft.settings;
                match draft.tab {
                    Tab::General => general(ui, s),
                    Tab::Scratch => {
                        for (disk, path) in Disk::ALL.into_iter().zip(&paths) {
                            ui.label(RichText::new(disk.label()).strong());
                            ui.horizontal(|ui| {
                                let slot = disk.slot(s);
                                let mut text = slot.clone().unwrap_or_default();
                                let field = ui.add(
                                    egui::TextEdit::singleline(&mut text)
                                        .hint_text(t!("프로젝트와 동일"))
                                        .desired_width(260.0),
                                );
                                field.widget_info(|| {
                                    egui::WidgetInfo::labeled(egui::Role::TextInput, true, disk.label())
                                });
                                if field.changed() {
                                    *slot = Some(text).filter(|t| !t.trim().is_empty());
                                }
                                if ui.button(t!("찾아보기…")).clicked() {
                                    browse = Some(Some(disk));
                                }
                                if ui.button(t!("프로젝트와 동일")).clicked() {
                                    *slot = None;
                                }
                            });
                            ui.label(
                                RichText::new(tf!("경로: {path}", path))
                                    .size(11.0)
                                    .color(theme::text_dim()),
                            );
                            ui.add_space(4.0);
                        }
                    }
                    Tab::Ingest => {
                        if ingest(ui, s) {
                            browse = Some(None);
                        }
                    }
                }
                done = super::tracks_dialog::buttons(ui, true);
            });
        if modal.should_close() && done.is_none() {
            done = Some(false);
        }
        if let Some(disk) = browse {
            let current = match disk {
                Some(disk) => disk.slot(&mut draft.settings).clone(),
                None => draft.settings.ingest.destination.clone(),
            };
            let start = current.map(PathBuf::from).unwrap_or_default();
            if let Some(folder) = (self.services.pick_export_folder)(&start) {
                let folder = Some(folder.to_string_lossy().into_owned());
                match disk {
                    Some(disk) => *disk.slot(&mut draft.settings) = folder,
                    None => draft.settings.ingest.destination = folder,
                }
            }
        }
        match done {
            Some(true) => self.apply_project_settings(draft.settings),
            Some(false) => {}
            None => self.project_settings = Some(draft),
        }
    }

    /// 확인: 창에 적힌 폴더는 이 컴퓨터가 고른 것으로 남기고(FilmCraft와 같다), 설정을 바꾼다.
    fn apply_project_settings(&mut self, settings: ProjectSettings) {
        let settings = settings.clamped();
        let scratch = &settings.scratch;
        let folders = [
            &scratch.captured,
            &scratch.video_previews,
            &scratch.audio_previews,
            &scratch.auto_save,
            &settings.ingest.destination,
        ];
        let mut remembered = false;
        for dir in folders.into_iter().flatten() {
            let dir = dir.trim();
            if !refused(dir) && !self.prefs.scratch_folders.iter().any(|c| c == dir) {
                self.prefs.scratch_folders.push(dir.to_string());
                remembered = true;
            }
        }
        if remembered {
            self.save_prefs();
        }
        if settings == *self.project.settings() {
            return;
        }
        self.edit(EditCommand::SetProjectSettings {
            settings: Box::new(settings),
        });
        // 비디오 미리 보기 폴더가 바뀌었으면 렌더 파일은 새 곳을 본다.
        self.render_files_follow();
    }
}

/// 일반 탭.
fn general(ui: &mut egui::Ui, s: &mut ProjectSettings) {
    let heading = |ui: &mut egui::Ui, text: &str| {
        ui.add_space(4.0);
        ui.label(RichText::new(text).strong());
    };
    let row = |ui: &mut egui::Ui, label: &str| {
        ui.label(RichText::new(label).color(theme::text_dim()));
    };
    heading(ui, t!("비디오 렌더링 및 재생"));
    ui.horizontal(|ui| {
        row(ui, t!("렌더러:"));
        // Katarina의 렌더러는 하나다(FFmpeg로 그리고 화면은 GPU로 보인다).
        ui.add_enabled_ui(false, |ui| {
            egui::ComboBox::from_id_salt("ps-renderer")
                .selected_text(t!("소프트웨어 전용"))
                .show_ui(ui, |_| {});
        });
    });
    heading(ui, t!("비디오"));
    ui.horizontal(|ui| {
        row(ui, t!("표시 형식:"));
        let combo = egui::ComboBox::from_id_salt("ps-video-display")
            .selected_text(display_label(s.video_display))
            .show_ui(ui, |ui| {
                for d in TimeDisplay::ALL {
                    ui.selectable_value(&mut s.video_display, d, display_label(d));
                }
            });
        combo
            .response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("비디오 표시 형식")));
    });
    heading(ui, t!("오디오"));
    ui.horizontal(|ui| {
        row(ui, t!("표시 형식:"));
        let shown = if s.audio_display_samples {
            t!("오디오 샘플")
        } else {
            t!("밀리초")
        };
        let combo = egui::ComboBox::from_id_salt("ps-audio-display")
            .selected_text(shown)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut s.audio_display_samples, true, t!("오디오 샘플"));
                ui.selectable_value(&mut s.audio_display_samples, false, t!("밀리초"));
            });
        combo
            .response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("오디오 표시 형식")));
    });
    heading(ui, t!("캡처"));
    ui.horizontal(|ui| {
        row(ui, t!("캡처 형식:"));
        let shown = match s.capture_format {
            CaptureFormat::Dv => "DV",
            CaptureFormat::Hdv => "HDV",
        };
        egui::ComboBox::from_id_salt("ps-capture")
            .selected_text(shown)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut s.capture_format, CaptureFormat::Dv, "DV");
                ui.selectable_value(&mut s.capture_format, CaptureFormat::Hdv, "HDV");
            });
    });
    heading(ui, t!("액션 및 제목 안전 영역"));
    for (label, area) in [
        (t!("제목 안전 영역"), &mut s.title_safe),
        (t!("액션 안전 영역"), &mut s.action_safe),
    ] {
        ui.horizontal(|ui| {
            row(ui, label);
            for (value, axis) in [(&mut area.0, t!("가로")), (&mut area.1, t!("세로"))] {
                let r = ui.add(DragValue::new(value).range(0.0..=50.0).suffix(" %").speed(0.1));
                r.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::SpinButton, true, tf!("{label} {axis}", label, axis))
                });
                ui.label(axis);
            }
        });
    }
}

/// 수집 설정 탭. 찾아보기를 누르면 참.
fn ingest(ui: &mut egui::Ui, s: &mut ProjectSettings) -> bool {
    let ing = &mut s.ingest;
    ui.checkbox(&mut ing.enabled, t!("수집"));
    ui.add_enabled_ui(ing.enabled, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(t!("동작:")).color(theme::text_dim()));
            let before = ing.action;
            let combo = egui::ComboBox::from_id_salt("ps-ingest-action")
                .selected_text(action_label(ing.action))
                .show_ui(ui, |ui| {
                    for a in IngestAction::ALL {
                        ui.selectable_value(&mut ing.action, a, action_label(a));
                    }
                });
            combo
                .response
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("수집 동작")));
            // 변환과 프록시는 사전 설정이 다르다: 동작을 바꾸면 그 동작의 기본값으로.
            if ing.action != before {
                ing.preset.clear();
            }
        });
        if ing.action != IngestAction::Copy {
            ui.horizontal(|ui| {
                ui.label(RichText::new(t!("사전 설정:")).color(theme::text_dim()));
                let presets = super::proxies::presets_for(ing.action == IngestAction::Transcode);
                let chosen = super::proxies::preset_index(&ing.preset, ing.action == IngestAction::Transcode);
                let combo = egui::ComboBox::from_id_salt("ps-ingest-preset")
                    .selected_text(presets[chosen].1)
                    .show_ui(ui, |ui| {
                        for (id, label) in &presets {
                            if ui.selectable_label(presets[chosen].0 == *id, *label).clicked() {
                                ing.preset = id.to_string();
                            }
                        }
                    });
                combo
                    .response
                    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("수집 사전 설정")));
            });
        }
    });
    let mut browse = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new(t!("대상 위치:")).color(theme::text_dim()));
        let mut text = ing.destination.clone().unwrap_or_default();
        let field = ui.add(
            egui::TextEdit::singleline(&mut text)
                .hint_text(t!("미디어 옆"))
                .desired_width(260.0),
        );
        field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("수집 대상 위치")));
        if field.changed() {
            ing.destination = Some(text).filter(|t| !t.trim().is_empty());
        }
        browse = ui.button(t!("찾아보기…")).clicked();
    });
    browse
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_from_the_project_file_is_used_only_when_chosen_here_or_inside_the_project() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("영화").join("영화.katarina");
        std::fs::create_dir_all(project.parent().unwrap()).unwrap();
        let elsewhere = root.path().join("다른 곳");
        let elsewhere_s = elsewhere.to_string_lossy().into_owned();
        // 이 컴퓨터에서 고른 폴더는 어디든 쓴다.
        assert_eq!(
            trusted_scratch(Some(&elsewhere_s), Some(&project), std::slice::from_ref(&elsewhere_s)),
            Some(elsewhere.clone())
        );
        // 고르지 않았으면 프로젝트 폴더 안이어야 한다(상대 경로는 프로젝트 폴더 기준).
        assert_eq!(trusted_scratch(Some(&elsewhere_s), Some(&project), &[]), None);
        let inner = project.parent().unwrap().join("미리 보기");
        assert_eq!(
            trusted_scratch(Some("미리 보기"), Some(&project), &[]).map(|p| p.file_name().unwrap().to_owned()),
            Some(inner.file_name().unwrap().to_owned())
        );
        assert_eq!(trusted_scratch(Some("../다른 곳"), Some(&project), &[]), None);
        // 저장하지 않은 프로젝트는 고른 폴더만 쓴다.
        assert_eq!(trusted_scratch(Some(&elsewhere_s), None, &[]), None);
        // 다른 컴퓨터를 가리키는 경로와 빈 값은 쓰지 않는다.
        for dir in ["\\\\server\\share\\x", "smb://server/x", "  ", ""] {
            assert_eq!(
                trusted_scratch(Some(dir), Some(&project), &[dir.to_string()]),
                None,
                "{dir}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_inside_the_project_pointing_outside_is_not_trusted() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("프로젝트");
        std::fs::create_dir_all(&folder).unwrap();
        let outside = root.path().join("밖");
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, folder.join("링크")).unwrap();
        let project = folder.join("p.katarina");
        assert_eq!(trusted_scratch(Some("링크/미리 보기"), Some(&project), &[]), None);
    }
}
