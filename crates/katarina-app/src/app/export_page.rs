//! 내보내기 화면: 왼쪽 대상, 가운데 미디어 파일 설정, 오른쪽 미리보기·범위·요약·내보내기 단추.
//!
//! 배치와 항목, 기본값은 FilmCraft(`crates/ui-egui/src/panels/export_mode.rs`, `export_mode/`)와
//! 같다. 기본 사전 설정은 "소스와 일치 – 적응형 높은 비트 전송률"이다. 파일 이름은 시퀀스
//! 이름, 위치는 저장한 프로젝트의 폴더(없으면 동영상 폴더)이고, 시퀀스에 시작·끝 표시가 있으면
//! 범위가 "소스 시작/끝"이 된다.

use std::path::{Path, PathBuf};

use eframe::egui::{
    self, Align2, Color32, ComboBox, CornerRadius, DragValue, Rect, RichText, Sense, Stroke, Ui, pos2, vec2,
};
use katarina_core::{FrameRate, RenderPlan, SeqFrame};
use katarina_export::{
    AudioCodec, BitrateMode, DEFAULT_PRESET, DnxhrProfile, ExportJob, ExportSettings, ExportStatus, ExrCompression,
    Format, HARDWARE_H264, Mux, Overlay, Picture, PixelAspect, ProResProfile, Profile, SampleSize, Scaling, preset_key,
    transparent_plan, write_overlay,
};
use katarina_i18n::{t, t_dyn, tc, tf, tn};

use super::{Action, KatarinaApp};
use crate::export_presets::ExportPreset;
use crate::icons::{self, Icon};
use crate::menu::Command;
use crate::text::{self, smpte};
use crate::theme;

/// 이 FFmpeg로 만들 수 없는 형식의 까닭.
const NO_ENCODER: &str = tn!("이 FFmpeg에 인코더가 없습니다");
const LABEL_W: f32 = 132.0;
const FRAME_RATES: [(u32, u32); 15] = [
    (10, 1),
    (12, 1),
    (25, 2),
    (15, 1),
    (24_000, 1001),
    (24, 1),
    (25, 1),
    (30_000, 1001),
    (30, 1),
    (50, 1),
    (60_000, 1001),
    (60, 1),
    (100, 1),
    (120_000, 1001),
    (120, 1),
];
const LEVELS: [&str; 12] = [
    "3.0", "3.1", "3.2", "4.0", "4.1", "4.2", "5.0", "5.1", "5.2", "6.0", "6.1", "6.2",
];
const SAMPLE_RATES: [u32; 4] = [32_000, 44_100, 48_000, 96_000];
const AUDIO_BITRATES: [u32; 5] = [128, 160, 192, 256, 320];

/// 자막 내보내기 옵션(FilmCraft와 같은 세 가지). 기본은 번인이다(FilmCraft는 없음): 자막을 넣고
/// 내보냈는데 자막이 없으면 빠뜨린 것처럼 보이기 때문이다. 이름은 FilmCraft의 번역("자막을 비디오에
/// 번인", "사이드카 파일 만들기") 대신 쉬운 말로 쓴다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaptionExport {
    None,
    #[default]
    Burn,
    Sidecar,
}

impl CaptionExport {
    fn name(self) -> &'static str {
        match self {
            CaptionExport::None => t!("없음"),
            CaptionExport::Burn => t!("영상에 자막 새기기"),
            CaptionExport::Sidecar => t!("영상 + 자막 파일 따로"),
        }
    }
}

/// 따로 쓰는 자막 파일의 형식(FilmCraft와 같은 두 가지, 기본은 SRT).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SidecarFormat {
    #[default]
    Srt,
    Vtt,
}

impl SidecarFormat {
    pub(super) fn name(self) -> &'static str {
        match self {
            SidecarFormat::Srt => t!("SubRip 자막(.srt)"),
            SidecarFormat::Vtt => "WebVTT(.vtt)",
        }
    }

    pub(super) fn extension(self) -> &'static str {
        match self {
            SidecarFormat::Srt => "srt",
            SidecarFormat::Vtt => "vtt",
        }
    }
}

/// 내보내는 동안 기억할 자막 일: 번인 그림을 둔 임시 폴더, 성공하면 따로 쓸 자막 파일(경로와 내용, 시작할 때
/// 만들어 둔다). 버리면 임시 폴더를 지운다.
#[derive(Debug, Default)]
pub(super) struct CaptionJob {
    pub burned: Option<PathBuf>,
    pub sidecar: Vec<(PathBuf, String)>,
}

impl Drop for CaptionJob {
    fn drop(&mut self) {
        if let Some(dir) = self.burned.take() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

impl CaptionJob {
    /// 내보내기가 성공했으면 자막 파일을 쓰고 그 수를 돌려준다(있는 파일은 덮어쓰지 않는다).
    pub(super) fn write_sidecars(&self) -> Result<usize, String> {
        for (path, text) in &self.sidecar {
            if path.exists() || std::fs::write(path, text).is_err() {
                return Err(tf!(
                    "자막 파일을 만들지 못했습니다(이미 있거나 쓸 수 없음): {path}",
                    path = path.display()
                ));
            }
        }
        Ok(self.sidecar.len())
    }
}

/// 내보내기 한 번에 필요한 것: 범위로 자른 계획, 목적지, 설정(번인 자막 포함), 자막 일. 시작할 때의 스냅샷이라
/// 이후의 편집과 상관없다(대기열은 이것을 담아 두었다가 차례로 내보낸다).
pub(super) struct Prepared {
    pub plan: RenderPlan,
    pub destination: PathBuf,
    pub settings: ExportSettings,
    pub captions: CaptionJob,
    /// 시퀀스 이름과, 고른 사전 설정(사용자 정의면 `None`).
    pub sequence: String,
    pub preset: Option<String>,
}

/// 내보낼 범위.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportRange {
    Entire,
    InOut,
    Custom,
}

/// 내보내기 화면의 입력.
pub struct ExportForm {
    pub file_name: String,
    pub location: String,
    pub settings: ExportSettings,
    /// 마지막으로 고른 사전 설정의 이름.
    pub preset: String,
    /// 사전 설정에서 바꾼 것이 있다(사전 설정이 "사용자 정의"로 보인다).
    pub custom: bool,
    pub range: ExportRange,
    /// 사용자 정의 범위(초).
    pub custom_range: (f64, f64),
    video_open: bool,
    audio_open: bool,
    mux_open: bool,
    captions_open: bool,
    metadata_open: bool,
    /// 자막 내보내기 옵션.
    pub captions: CaptionExport,
    /// 따로 쓰는 자막 파일의 형식.
    pub sidecar: SidecarFormat,
    /// 마지막으로 맞춘 시퀀스 표시(바뀌면 범위를 다시 고른다).
    range_for: Option<(Option<i64>, Option<i64>)>,
}

impl ExportForm {
    /// `settings`로 시작하는 입력.
    pub fn new(settings: ExportSettings) -> Self {
        Self {
            file_name: String::new(),
            location: String::new(),
            settings,
            preset: DEFAULT_PRESET.to_string(),
            custom: false,
            range: ExportRange::Entire,
            custom_range: (0.0, 0.0),
            video_open: true,
            audio_open: true,
            mux_open: false,
            captions_open: true,
            metadata_open: false,
            captions: CaptionExport::default(),
            sidecar: SidecarFormat::default(),
            range_for: None,
        }
    }

    /// 빠른 내보내기의 입력: 사전 설정, 파일 이름과 폴더, 범위는 시작·끝 표시를 따른다(`marked`면 소스 시작/끝).
    pub(super) fn quick(preset: &ExportPreset, file_name: String, location: String, marked: bool) -> Self {
        Self {
            file_name,
            location,
            preset: preset.name.clone(),
            range: if marked {
                ExportRange::InOut
            } else {
                ExportRange::Entire
            },
            ..Self::new(preset.settings.clone())
        }
    }
}

/// 파일 이름으로 쓸 수 있게 고친다(글자, 숫자, 공백, `-_().` 말고는 `_`).
pub fn file_safe(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_().".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let safe = safe.trim().trim_matches('.').to_string();
    if safe.is_empty() {
        t!("시퀀스").to_string()
    } else {
        safe
    }
}

pub(super) fn bytes_text(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.2} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.1} MB", b / 1e6)
    } else {
        format!("{:.0} KB", b / 1e3)
    }
}

fn rate_text(rate: FrameRate) -> String {
    text::frame_rate(rate)
}

impl KatarinaApp {
    /// 시퀀스가 바뀌었으면 파일 이름·위치·범위의 기본값을 다시 맞춘다.
    pub(super) fn sync_export_form(&mut self) {
        let Some(sequence) = self.project.sequence() else {
            return;
        };
        if self.export_form.file_name.is_empty() {
            self.export_form.file_name = sequence.name.clone();
        }
        if self.export_form.location.is_empty() {
            let folder = self
                .project_path
                .as_ref()
                .and_then(|p| p.parent())
                .map(Path::to_path_buf)
                .or_else(|| self.services.export_folder.clone())
                .unwrap_or_else(|| PathBuf::from("."));
            self.export_form.location = folder.display().to_string();
        }
        let marks = sequence.marks();
        let now = Some((marks.mark_in.map(|f| f.0), marks.mark_out.map(|f| f.0)));
        if self.export_form.range_for != now {
            self.export_form.range_for = now;
            self.export_form.range = if marks.is_empty() {
                ExportRange::Entire
            } else {
                ExportRange::InOut
            };
        }
    }

    /// 내보낼 계획: 범위로 자른 시퀀스. 알파를 담는 형식이면 클립이 없는 곳을 투명하게 그린다.
    pub(super) fn export_plan(&self) -> Option<RenderPlan> {
        let mut plan = self.project.render_plan().ok()?;
        if self.export_form.settings.keeps_alpha() {
            plan = transparent_plan(self.project.sequence()?, &plan).ok()?;
        }
        if self.export_form.range == ExportRange::Entire {
            return Some(plan);
        }
        let (start, end) = self.export_span()?;
        Some(plan.slice(start, end))
    }

    /// 내보낼 시퀀스 구간 `[start, end)`.
    fn export_span(&self) -> Option<(SeqFrame, SeqFrame)> {
        let sequence = self.project.sequence()?;
        let fps = sequence.frame_rate().as_f64();
        let (start, end) = match self.export_form.range {
            ExportRange::Entire => (SeqFrame(0), SeqFrame(sequence.duration())),
            ExportRange::InOut => sequence.marked_range(),
            ExportRange::Custom => (
                SeqFrame((self.export_form.custom_range.0 * fps).round() as i64),
                SeqFrame((self.export_form.custom_range.1 * fps).round() as i64),
            ),
        };
        (end > start).then_some((start, end))
    }

    /// 범위 안의 자막을 시퀀스 크기로 그려 임시 폴더에 두고, 얹을 그림 흐름을 돌려준다. 그림은 모두
    /// 자막 칸들을 다 덮는 같은 크기의 칸에 그린다(FFmpeg 입력 하나로 얹기 위해).
    pub(super) fn burn_captions(&self, start: SeqFrame, end: SeqFrame) -> std::io::Result<Option<(PathBuf, Overlay)>> {
        let Some(sequence) = self.project.sequence() else {
            return Ok(None);
        };
        let spans = sequence.caption_spans(start, end);
        if spans.is_empty() {
            return Ok(None);
        }
        let output = sequence.output();
        let burned: Vec<(i64, i64, Vec<crate::captions::Burned>)> = spans
            .iter()
            .map(|(a, b, items)| {
                let image = crate::captions::burn(items, output.width, output.height);
                (*a, *b, image.into_iter().collect())
            })
            .collect();
        let images = || burned.iter().flat_map(|(_, _, images)| images);
        let (Some(x0), Some(y0), Some(x1), Some(y1)) = (
            images().map(|i| i.x).min(),
            images().map(|i| i.y).min(),
            images().map(|i| i.x + i.width).max(),
            images().map(|i| i.y + i.height).max(),
        ) else {
            return Ok(None);
        };
        let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
        let pictures = burned.iter().map(|(a, b, images)| {
            let mut rgba = vec![0u8; w * h * 4];
            for image in images {
                let (dx, dy) = ((image.x - x0) as usize, (image.y - y0) as usize);
                let row = image.width as usize * 4;
                for (r, line) in image.rgba.chunks_exact(row).enumerate() {
                    let at = ((dy + r) * w + dx) * 4;
                    rgba[at..at + row].copy_from_slice(line);
                }
            }
            Picture {
                start: *a,
                end: *b,
                rgba,
            }
        });
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("katarina-captions-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        match write_overlay(&dir, sequence.frame_rate(), (x0, y0, w as u32, h as u32), pictures) {
            Ok(overlay) => Ok(Some((dir, overlay))),
            Err(e) => {
                let _ = std::fs::remove_dir_all(&dir);
                Err(e)
            }
        }
    }

    /// 따로 쓸 자막 파일들: `[start, end)`의 자막을 트랙마다. 이름은 고른 목적지의 것이다(그림 시퀀스는 첫 그림이
    /// 아니라 고른 이름). 첫 자막 트랙은 영상과 같은 이름, 나머지는 트랙 이름을 붙인다.
    fn sidecar_files(&self, (start, end): (SeqFrame, SeqFrame), destination: &Path) -> Vec<(PathBuf, String)> {
        let Some(sequence) = self.project.sequence() else {
            return Vec::new();
        };
        let (format, rate) = (self.export_form.sidecar, sequence.frame_rate());
        let ext = format.extension();
        let mut files = Vec::new();
        for (k, track) in sequence.caption_tracks().iter().enumerate() {
            let text = match format {
                SidecarFormat::Srt => katarina_core::write_srt_range(track, rate, start, end),
                SidecarFormat::Vtt => katarina_core::write_vtt_range(track, rate, start, end),
            };
            if text.is_empty() {
                continue;
            }
            let path = if k == 0 {
                destination.with_extension(ext)
            } else {
                destination.with_extension(format!("{}.{ext}", track.name))
            };
            files.push((path, text));
        }
        files
    }

    /// 내보낼 파일 경로. 이름이 형식의 확장자로 끝나지 않으면 붙인다(AAC 오디오는 .aac로 끝나면 그대로 두어
    /// ADTS로 쓴다). 그림 시퀀스는 이 이름 뒤에 번호를 붙인다.
    pub(super) fn export_destination(&self) -> PathBuf {
        let mut name = file_safe(&self.export_form.file_name);
        let lower = name.to_lowercase();
        let settings = &self.export_form.settings;
        let ext = settings.extension();
        let adts = settings.format == Format::Aac && lower.ends_with(".aac");
        if !lower.ends_with(&format!(".{ext}")) && !adts {
            name.push('.');
            name.push_str(ext);
        }
        PathBuf::from(&self.export_form.location).join(name)
    }

    /// 이 FFmpeg에 지금 형식의 인코더가 없다(아직 확인 중이면 있다고 본다).
    fn format_missing(&self, format: Format) -> bool {
        matches!(&self.encoders, Some(Ok(encoders)) if !encoders.has(format.encoder()))
    }

    /// 지금 입력으로 내보낼 것을 준비한다(번인할 자막은 여기서 그린다). 할 수 없으면 알릴 말.
    pub(super) fn prepare_export(&self) -> Result<Prepared, String> {
        if self.format_missing(self.export_form.settings.format) {
            return Err(format!("{}.", t_dyn(NO_ENCODER)));
        }
        let (Some(plan), Some(sequence)) = (self.export_plan(), self.project.sequence()) else {
            return Err(t!("내보낼 범위가 비어 있습니다.").into());
        };
        let destination = self.export_destination();
        let mut settings = self.export_form.settings.clone();
        let mut captions = CaptionJob::default();
        // 소리만 내보내면 자막도 없다.
        let span = self.export_span().filter(|_| !settings.format.is_audio_only());
        match (self.export_form.captions, span) {
            (CaptionExport::Burn, Some((start, end))) => match self.burn_captions(start, end) {
                Ok(Some((dir, overlay))) => {
                    settings.overlay = Some(overlay);
                    captions.burned = Some(dir);
                }
                Ok(None) => {}
                Err(e) => return Err(tf!("자막을 그리지 못했습니다: {e}", e)),
            },
            (CaptionExport::Sidecar, Some(span)) => captions.sidecar = self.sidecar_files(span, &destination),
            _ => {}
        }
        Ok(Prepared {
            plan,
            destination,
            settings,
            captions,
            sequence: sequence.name.clone(),
            preset: (!self.export_form.custom).then(|| self.export_form.preset.clone()),
        })
    }

    pub(super) fn start_export(&mut self) {
        if !self.can_export() {
            return;
        }
        match self.prepare_export() {
            Ok(prepared) => {
                self.start_prepared(prepared);
            }
            Err(error) => self.say(super::MessageKind::Error, error),
        }
    }

    /// 준비한 내보내기를 바로 시작한다. 시작했으면 `true`(못 하면 까닭을 알린다).
    pub(super) fn start_prepared(&mut self, prepared: Prepared) -> bool {
        let Ok(tools) = self.tools.clone() else { return false };
        self.pause();
        let ctx = self.ctx.clone();
        let Prepared {
            plan,
            destination,
            settings,
            captions,
            ..
        } = prepared;
        match ExportJob::start(&tools, plan, &destination, &settings, move || ctx.request_repaint()) {
            Ok(job) => {
                self.export = Some(job);
                self.export_captions = captions;
                self.message = None;
                true
            }
            Err(error) => {
                self.say(super::MessageKind::Error, text::export_error(&error));
                false
            }
        }
    }

    pub(super) fn export_page(&mut self, ui: &mut Ui, rect: Rect, actions: &mut Vec<Action>) {
        self.sync_export_form();
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 0.0, theme::app_bg());
        let left = Rect::from_min_max(rect.min, pos2(rect.left() + 300.0, rect.bottom()));
        let right_w = (rect.width() * 0.4).clamp(360.0, 640.0);
        let right = Rect::from_min_max(pos2(rect.right() - right_w, rect.top()), rect.max);
        let middle = Rect::from_min_max(
            pos2(left.right() + 4.0, rect.top()),
            pos2(right.left() - 4.0, rect.bottom()),
        );
        for r in [left, middle, right] {
            painter.rect_filled(r, 0.0, theme::panel_bg());
        }
        if self.project.sequence().is_none() {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                t!("내보낼 시퀀스를 여세요"),
                theme::ui(13.0),
                theme::text_faint(),
            );
            return;
        }

        // 왼쪽: 대상.
        painter.text(
            left.min + vec2(16.0, 22.0),
            Align2::LEFT_CENTER,
            t!("대상"),
            theme::semibold(13.0),
            theme::text(),
        );
        let row = Rect::from_min_size(left.min + vec2(8.0, 38.0), vec2(left.width() - 16.0, 26.0));
        painter.rect_filled(row, 4.0, theme::row_selected());
        painter.text(
            pos2(row.left() + 12.0, row.center().y),
            Align2::LEFT_CENTER,
            tc!("export", "미디어 파일"),
            theme::ui(12.5),
            theme::text(),
        );
        self.queue_column(ui, Rect::from_min_max(pos2(left.left(), row.bottom() + 4.0), left.max));

        // 내보내는 동안(대기열 포함)은 설정을 바꿀 수 없다.
        let running = self.export.is_some() || self.queue.busy();
        let mut column = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(middle.shrink2(vec2(14.0, 10.0)))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        column.add_enabled_ui(!running, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| self.settings_column(ui));
        });
        self.preview_column(ui, right, actions);
    }

    /// 가운데: 미디어 파일 설정. 보이는 묶음과 칸은 형식에 따른다(FilmCraft와 같다).
    fn settings_column(&mut self, ui: &mut Ui) {
        let plan = self.project.render_plan().ok();
        let has_captions = self
            .project
            .sequence()
            .is_some_and(|s| s.caption_tracks().iter().any(|t| !t.captions().is_empty()));
        let missing: Vec<Format> = Format::ALL.into_iter().filter(|f| self.format_missing(*f)).collect();
        let unavailable = |f: Format| missing.contains(&f).then_some(t_dyn(NO_ENCODER));
        // 이 FFmpeg에 하드웨어 H.264 인코더가 있다(확인을 마쳤을 때만).
        let hardware = matches!(&self.encoders, Some(Ok(e)) if HARDWARE_H264.is_some_and(|n| e.has(n)));
        let form = &mut self.export_form;
        let before = form.settings.clone();
        let mut chosen = false;
        ui.label(
            RichText::new(tc!("export", "미디어 파일"))
                .font(theme::semibold(14.0))
                .color(theme::text()),
        );
        ui.add_space(8.0);
        field(ui, t!("파일 이름"), |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut form.file_name)
                    .hint_text(t!("파일 이름"))
                    .desired_width(f32::INFINITY),
            );
        });
        let mut pick = false;
        field(ui, t!("위치"), |ui| {
            pick = ui.button("…").on_hover_text(t!("폴더 고르기")).clicked();
            ui.add(
                egui::TextEdit::singleline(&mut form.location)
                    .hint_text(t!("위치"))
                    .desired_width(f32::INFINITY),
            );
        });
        if pick && let Some(folder) = (self.services.pick_export_folder)(Path::new(&self.export_form.location)) {
            self.export_form.location = folder.display().to_string();
        }
        // 사전 설정 목록: 즐겨찾기, 분류마다의 사전 설정, 사전 설정 더 보기…(FilmCraft와 같다).
        let all = self.presets.all();
        let favorites: Vec<&ExportPreset> = all.iter().filter(|p| self.presets.is_favorite(&p.name)).collect();
        let mut more = false;
        let form = &mut self.export_form;
        field(ui, t!("사전 설정"), |ui| {
            let shown = if form.custom {
                t!("사용자 정의").to_string()
            } else {
                t_dyn(&form.preset).to_string()
            };
            let width = ui.available_width();
            combo(ui, t!("사전 설정"), shown, Some(width), |ui| {
                let mut pick = |ui: &mut Ui, preset: &ExportPreset| {
                    let selected = !form.custom && preset_key(&form.preset) == preset_key(&preset.name);
                    let response = ui.add_enabled(
                        unavailable(preset.settings.format).is_none(),
                        egui::Button::selectable(selected, t_dyn(&preset.name)),
                    );
                    let response = match unavailable(preset.settings.format) {
                        Some(why) => response.on_disabled_hover_text(why),
                        None => response.on_hover_text(t_dyn(&preset.description)),
                    };
                    if response.clicked() {
                        apply_preset(form, preset);
                        chosen = true;
                    }
                };
                if !favorites.is_empty() {
                    heading(ui, t!("즐겨찾기"));
                    for preset in &favorites {
                        pick(ui, preset);
                    }
                    ui.separator();
                }
                let mut category = "";
                for preset in &all {
                    if preset.category != category {
                        category = &preset.category;
                        heading(ui, t_dyn(category));
                    }
                    pick(ui, preset);
                }
                ui.separator();
                more |= ui.button(t!("사전 설정 더 보기…")).clicked();
            });
        });
        field(ui, "", |ui| {
            more |= ui.link(RichText::new(t!("사전 설정 더 보기…")).size(11.5)).clicked();
        });
        if more {
            self.open_preset_manager();
        }
        let form = &mut self.export_form;
        let s = &mut form.settings;
        field(ui, t!("형식"), |ui| {
            let width = ui.available_width();
            combo(ui, t!("형식"), s.format.label(), Some(width), |ui| {
                for format in Format::ALL {
                    if option(ui, s.format == format, format.label(), unavailable(format)) && s.format != format {
                        s.switch_format(format);
                    }
                }
            });
        });
        if let Some(why) = unavailable(s.format) {
            field(ui, "", |ui| {
                ui.label(RichText::new(why).size(11.5).color(theme::DANGER));
            });
        }
        ui.add_space(6.0);

        // 비디오.
        if !s.format.is_audio_only() && section(ui, t!("비디오"), &mut form.video_open) {
            video_fields(ui, s, plan.as_ref(), hardware);
        }

        // 오디오(그림 시퀀스와 GIF는 소리가 없다).
        if s.format.carries_audio() && section(ui, t!("오디오"), &mut form.audio_open) {
            audio_fields(ui, s, plan.as_ref().map_or(48_000, |p| p.sample_rate));
        }

        if s.format == Format::H264 && section(ui, t!("멀티플렉서"), &mut form.mux_open) {
            field(ui, t!("멀티플렉서"), |ui| {
                let label = |m: Mux| match m {
                    Mux::Mp4 => "MP4",
                    Mux::QuickTime => "QuickTime",
                };
                combo(ui, t!("멀티플렉서"), label(s.mux), None, |ui| {
                    for m in [Mux::Mp4, Mux::QuickTime] {
                        ui.selectable_value(&mut s.mux, m, label(m));
                    }
                });
            });
        }
        if !s.format.is_audio_only() && section(ui, t!("자막"), &mut form.captions_open) {
            if !has_captions {
                ui.label(
                    RichText::new(t!("시퀀스에 자막 트랙이 없습니다."))
                        .size(11.5)
                        .color(theme::text_dim()),
                );
            }
            field(ui, t!("내보내기 옵션"), |ui| {
                let width = ui.available_width();
                combo(ui, t!("내보내기 옵션"), form.captions.name(), Some(width), |ui| {
                    for option in [CaptionExport::None, CaptionExport::Burn, CaptionExport::Sidecar] {
                        ui.selectable_value(&mut form.captions, option, option.name());
                    }
                });
            });
            if form.captions == CaptionExport::Sidecar {
                field(ui, t!("파일 형식"), |ui| {
                    combo(ui, t!("파일 형식"), form.sidecar.name(), None, |ui| {
                        for format in [SidecarFormat::Srt, SidecarFormat::Vtt] {
                            ui.selectable_value(&mut form.sidecar, format, format.name());
                        }
                    });
                });
            }
        }
        if s.format.has_metadata() && section(ui, t!("메타데이터"), &mut form.metadata_open) {
            let m = &mut s.metadata;
            for (name, value) in [
                (t!("제목"), &mut m.title),
                (t!("작성자"), &mut m.creator),
                (t!("저작권"), &mut m.copyright),
                (t!("설명"), &mut m.description),
                (t!("주석"), &mut m.comment),
            ] {
                field(ui, name, |ui| {
                    let response = ui.add(egui::TextEdit::singleline(value).desired_width(f32::INFINITY));
                    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
                });
            }
        }
        if !chosen && form.settings != before {
            form.custom = true;
        }
    }

    /// 오른쪽: 미리보기, 재생 단추, 범위, 비율 조정, 요약, 예상 크기, 내보내기 단추.
    fn preview_column(&mut self, ui: &mut Ui, column: Rect, actions: &mut Vec<Action>) {
        let painter = ui.painter().clone();
        let Some(sequence) = self.project.sequence() else {
            return;
        };
        let rate = sequence.frame_rate();
        let (total, at) = (sequence.duration(), self.project.playhead().0);
        let settings = self.export_form.settings.clone();
        let full = self.project.render_plan().ok();
        let ((ow, oh), out_rate) = full.as_ref().map_or(((1920, 1080), rate), |p| settings.output(p));

        // 미리보기(출력 비율).
        let preview_h = (column.height() * 0.42).max(160.0);
        let area = Rect::from_min_size(column.min + vec2(14.0, 14.0), vec2(column.width() - 28.0, preview_h));
        painter.rect_filled(area, 0.0, Color32::BLACK);
        // 보이는 비율: 픽셀 종횡비만큼 가로가 넓다.
        let (par_n, par_d) = settings.pixel_aspect.ratio();
        let picture = vec2(ow as f32 * par_n as f32 / par_d as f32, oh.max(1) as f32);
        let scale = (area.width() / picture.x).min(area.height() / picture.y);
        let frame = Rect::from_center_size(area.center(), picture * scale);
        let audio_only = settings.format.is_audio_only();
        if audio_only {
            painter.text(
                area.center(),
                Align2::CENTER_CENTER,
                t!("오디오만"),
                theme::ui(13.0),
                theme::text_faint(),
            );
        } else if let Some(texture) = &self.texture {
            let image = texture.resolution_vec2();
            let fit = (frame.width() / image.x).min(frame.height() / image.y);
            let shown = Rect::from_center_size(frame.center(), image * fit);
            painter.image(
                texture.id(),
                shown,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
            // 번인하면 내보낸 영상처럼 자막을 얹어 보인다.
            if self.export_form.captions == CaptionExport::Burn {
                crate::captions::paint(&painter, shown, &self.shown_captions());
            }
        }

        // 타임코드, 스크럽 막대, 재생 단추.
        let mut y = area.bottom() + 10.0;
        painter.text(
            pos2(area.left(), y + 8.0),
            Align2::LEFT_CENTER,
            format!("{} / {}", smpte(at, rate), smpte((total - 1).max(0), rate)),
            theme::ui(12.0),
            theme::timecode_color(),
        );
        y += 20.0;
        let bar = Rect::from_min_size(pos2(area.left(), y), vec2(area.width(), 14.0));
        painter.hline(bar.x_range(), bar.center().y, Stroke::new(2.0, theme::separator()));
        if total > 0 {
            let x = bar.left() + bar.width() * at as f32 / total as f32;
            painter.circle_filled(pos2(x, bar.center().y), 5.0, theme::playhead());
            let response = ui.interact(bar, egui::Id::unique("export-scrub"), Sense::click_and_drag());
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, t!("재생 헤드")));
            if let Some(p) = response
                .interact_pointer_pos()
                .filter(|_| response.clicked() || response.dragged())
            {
                let f = ((p.x - bar.left()) / bar.width()).clamp(0.0, 1.0);
                actions.push(Action::Seek(SeqFrame((f * total as f32) as i64)));
            }
        }
        y += 22.0;
        let buttons = [
            (Icon::GoToIn, Command::GoToIn, t!("시작 표시로 이동")),
            (Icon::StepBack, Command::StepBack, t!("1프레임 뒤로")),
            (
                if self.playing() { Icon::Pause } else { Icon::Play },
                Command::PlayStop,
                t!("재생/정지"),
            ),
            (Icon::StepForward, Command::StepForward, t!("1프레임 앞으로")),
            (Icon::GoToOut, Command::GoToOut, t!("끝 표시로 이동")),
        ];
        let start = area.center().x - (5.0 * 28.0 + 4.0 * 4.0) / 2.0;
        for (k, (icon, command, tip)) in buttons.into_iter().enumerate() {
            let r = Rect::from_min_size(pos2(start + k as f32 * 32.0, y), vec2(28.0, 28.0));
            let response = ui
                .interact(r, egui::Id::unique(("export-transport", k)), Sense::click())
                .on_hover_text(tip);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
            if response.hovered() {
                painter.rect_filled(r, 4.0, theme::hover());
            }
            icons::paint(&painter, r.shrink(5.0), icon, theme::text_dim());
            if response.clicked() {
                actions.push(Action::Monitor(
                    crate::monitor::MonitorKind::Program,
                    crate::monitor::MonitorEvent::Command(command),
                ));
            }
        }
        y += 40.0;

        // 범위, 비율 조정, 요약.
        let plan = self.export_plan();
        let has_marks = !sequence.marks().is_empty();
        let mut rows = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    pos2(area.left(), y),
                    pos2(area.right(), column.bottom() - 56.0),
                ))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        let running = self.export.is_some() || self.queue.busy();
        rows.add_enabled_ui(!running, |ui| {
            let form = &mut self.export_form;
            field(ui, t!("범위"), |ui| {
                let label = |r: ExportRange| match r {
                    ExportRange::Entire => t!("전체 소스"),
                    ExportRange::InOut => t!("소스 시작/끝"),
                    ExportRange::Custom => t!("사용자 정의"),
                };
                combo(ui, t!("범위"), label(form.range), Some(140.0), |ui| {
                    ui.selectable_value(&mut form.range, ExportRange::Entire, label(ExportRange::Entire));
                    ui.add_enabled_ui(has_marks, |ui| {
                        ui.selectable_value(&mut form.range, ExportRange::InOut, label(ExportRange::InOut));
                    });
                    if ui
                        .selectable_label(form.range == ExportRange::Custom, label(ExportRange::Custom))
                        .clicked()
                    {
                        form.range = ExportRange::Custom;
                        if form.custom_range.1 <= form.custom_range.0 {
                            form.custom_range = (0.0, total as f64 / rate.as_f64());
                        }
                    }
                });
                if let Some(plan) = &plan {
                    let seconds = plan.total_frames as f64 / rate.as_f64();
                    ui.label(
                        RichText::new(tf!(
                            "{frames}프레임 ({seconds}초)",
                            frames = plan.total_frames,
                            seconds = format!("{seconds:.2}")
                        ))
                        .color(theme::text_dim()),
                    );
                }
            });
            if form.range == ExportRange::Custom {
                let length = total as f64 / rate.as_f64();
                field(ui, "", |ui| {
                    ui.label(tc!("range", "시작"));
                    ui.add(
                        DragValue::new(&mut form.custom_range.0)
                            .range(0.0..=length)
                            .speed(0.05)
                            .suffix(tc!("suffix", "초")),
                    );
                    ui.label(tc!("range", "끝"));
                    ui.add(
                        DragValue::new(&mut form.custom_range.1)
                            .range(0.0..=length)
                            .speed(0.05)
                            .suffix(tc!("suffix", "초")),
                    );
                });
            }
            if !audio_only {
                field(ui, t!("비율 조정"), |ui| {
                    let label = |s: Scaling| match s {
                        Scaling::Fit => t!("맞춤 비율"),
                        Scaling::Fill => t!("채우기 비율"),
                        Scaling::Stretch => t!("늘려서 채우기"),
                    };
                    let s = &mut form.settings.scaling;
                    combo(ui, t!("비율 조정"), label(*s), None, |ui| {
                        for option in [Scaling::Fit, Scaling::Fill, Scaling::Stretch] {
                            ui.selectable_value(s, option, label(option));
                        }
                    });
                });
            }
        });
        rows.add_space(6.0);
        // 요약.
        let destination = self.export_destination();
        let s = &self.export_form.settings;
        let format_line = match s.format {
            Format::H264 => format!("H.264, {}", if s.quicktime() { "QuickTime" } else { "MP4" }),
            f if s.quicktime() => format!("{}, QuickTime", f.label()),
            f if f.is_image_sequence() => tf!("{format}, 이미지 시퀀스", format = f.label()),
            f => f.label().to_string(),
        };
        let video_line = (!audio_only).then(|| summary_video(s, plan.as_ref(), (ow, oh), out_rate));
        let audio_line = if plan.as_ref().is_some_and(|p| s.has_audio(p)) {
            summary_audio(s, plan.as_ref().map_or(48_000, |p| s.audio_rate(p)))
        } else {
            t!("오디오 없음").to_string()
        };
        let source_line = tf!(
            "시퀀스, {w}×{h}, {rate}, {hz} Hz",
            w = sequence.output().width,
            h = sequence.output().height,
            rate = rate_text(rate),
            hz = sequence.sample_rate()
        );
        let range_line = plan.as_ref().map_or_else(
            || t!("범위가 비어 있습니다").to_string(),
            |p| {
                tf!(
                    "범위 ({seconds}초)",
                    seconds = format!("{:.2}", p.total_frames as f64 / rate.as_f64())
                )
            },
        );
        egui::Frame::new()
            .fill(theme::field_bg())
            .corner_radius(CornerRadius::same(4))
            .inner_margin(10.0)
            .show(&mut rows, |ui| {
                ui.set_width(ui.available_width());
                let rows = [
                    Some((t!("출력"), destination.display().to_string())),
                    Some(("", format_line)),
                    video_line.map(|line| ("", line)),
                    Some(("", audio_line)),
                    Some((t!("소스"), source_line)),
                    Some(("", range_line)),
                ];
                for (name, value) in rows.into_iter().flatten() {
                    ui.horizontal(|ui| {
                        super::panels::cell(ui, 48.0, RichText::new(name).size(11.5).color(theme::text_dim()));
                        ui.add(egui::Label::new(RichText::new(value).size(11.5).color(theme::text())).truncate());
                    });
                }
            });
        if let Some(bytes) = plan.as_ref().and_then(|p| s.estimated_bytes(p)) {
            rows.add_space(4.0);
            rows.label(
                RichText::new(tf!("예상 파일 크기: {size}", size = bytes_text(bytes)))
                    .size(11.5)
                    .color(theme::text_dim()),
            );
        }

        // 대기열로 보내기(테두리 단추)와 내보내기 단추(바로 내보내는 중이면 취소, 대기열이 도는 중이면 내보내는 중).
        let button = Rect::from_min_size(pos2(column.right() - 120.0, column.bottom() - 44.0), vec2(104.0, 30.0));
        let queue_button = Rect::from_min_size(pos2(button.left() - 130.0, button.top()), vec2(122.0, 30.0));
        let available = plan.is_some() && !self.format_missing(settings.format);
        let queue_enabled = self.can_queue() && available;
        let response = ui.interact(queue_button, egui::Id::unique("send-to-queue"), Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, queue_enabled, t!("대기열로 보내기")));
        painter.rect_stroke(
            queue_button,
            15.0,
            Stroke::new(
                1.0,
                if queue_enabled && response.hovered() {
                    theme::text()
                } else {
                    theme::text_dim()
                },
            ),
            egui::StrokeKind::Inside,
        );
        painter.text(
            queue_button.center(),
            Align2::CENTER_CENTER,
            t!("대기열로 보내기"),
            theme::semibold(12.5),
            if queue_enabled {
                theme::text()
            } else {
                theme::text_faint()
            },
        );
        if response.clicked() && queue_enabled {
            actions.push(Action::SendToQueue);
        }
        let running = matches!(
            self.export.as_ref().map(ExportJob::status),
            Some(ExportStatus::Running { .. })
        );
        let queued = !running && self.queue.busy();
        let enabled = running || (self.can_export() && available);
        let label = match (running, queued) {
            (true, _) => t!("취소"),
            (false, true) => t!("내보내는 중"),
            (false, false) => t!("내보내기"),
        };
        let response = ui.interact(button, egui::Id::unique("export-button"), Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
        let fill = match (running, enabled, response.hovered()) {
            (true, _, _) => theme::DANGER,
            (false, false, _) => theme::pressed(),
            (false, true, true) => Color32::from_rgb(0x3f, 0x7c, 0xe8),
            (false, true, false) => theme::accent(),
        };
        painter.rect_filled(button, 15.0, fill);
        painter.text(
            button.center(),
            Align2::CENTER_CENTER,
            label,
            theme::semibold(13.0),
            Color32::WHITE,
        );
        if response.clicked() && enabled {
            actions.push(if running {
                Action::CancelExport
            } else {
                Action::StartExport
            });
        }
    }
}

/// 사전 설정을 고른다: 모든 설정을 바꾼다(숨은 x264 속도만 그대로 둔다).
pub(super) fn apply_preset(form: &mut ExportForm, preset: &ExportPreset) {
    form.settings = ExportSettings {
        preset: form.settings.preset.clone(),
        ..preset.settings.clone()
    };
    form.preset = preset.name.clone();
    form.custom = false;
}

/// 목록 안의 작은 머리글(즐겨찾기, 분류).
fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(11.0).color(theme::text_faint()));
}

/// 목록 단추. 화면 읽기에는 칸 이름으로 알린다.
fn combo(
    ui: &mut Ui,
    name: &str,
    selected: impl Into<egui::WidgetText>,
    width: Option<f32>,
    add: impl FnOnce(&mut Ui),
) {
    // 사전 설정 목록이 길어 기본(200)보다 높게 펼친다.
    let mut combo = ComboBox::from_id_salt(("export", name))
        .selected_text(selected)
        .height(480.0);
    if let Some(width) = width {
        combo = combo.width(width);
    }
    let response = combo.show_ui(ui, add).response;
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, ui.is_enabled(), name));
}

/// 이름 칸(132)과 값 칸 한 줄.
fn field(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        super::panels::cell(ui, LABEL_W, RichText::new(name).size(12.0).color(theme::text_dim()));
        add(ui);
    });
}

/// 접히는 묶음의 머리(22, 꺾쇠와 굵은 글자). 펼쳐져 있으면 `true`.
fn section(ui: &mut Ui, title: &str, open: &mut bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, *open, title));
    if response.hovered() {
        ui.painter().rect_filled(rect, 4.0, theme::hover());
    }
    let c = pos2(rect.left() + 10.0, rect.center().y);
    let points = if *open {
        vec![
            pos2(c.x - 4.0, c.y - 2.0),
            pos2(c.x + 4.0, c.y - 2.0),
            pos2(c.x, c.y + 3.0),
        ]
    } else {
        vec![
            pos2(c.x - 2.0, c.y - 4.0),
            pos2(c.x + 3.0, c.y),
            pos2(c.x - 2.0, c.y + 4.0),
        ]
    };
    ui.painter()
        .add(egui::Shape::convex_polygon(points, theme::text_dim(), Stroke::NONE));
    ui.painter().text(
        pos2(rect.left() + 20.0, rect.center().y),
        Align2::LEFT_CENTER,
        title,
        theme::semibold(12.0),
        theme::text(),
    );
    if response.clicked() {
        *open = !*open;
    }
    *open
}

/// 목록 항목. 고를 수 없으면(`unavailable`) 흐리게 하고 마우스를 올리면 까닭을 보인다. 눌렀으면 `true`.
fn option(ui: &mut Ui, selected: bool, label: &str, unavailable: Option<&str>) -> bool {
    let response = ui.add_enabled(unavailable.is_none(), egui::Button::selectable(selected, label));
    match unavailable {
        Some(why) => {
            response.on_disabled_hover_text(why);
            false
        }
        None => response.clicked(),
    }
}

/// 이름 있는 숫자 칸.
fn number(ui: &mut Ui, name: &str, drag: DragValue) {
    let response = ui.add(drag);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, ui.is_enabled(), name));
}

/// 비디오 묶음의 칸들: 공통(크기, 프레임 속도, 종횡비, 알파)과 형식마다의 것.
/// `hardware`: 하드웨어 H.264 인코더가 있다.
fn video_fields(ui: &mut Ui, s: &mut ExportSettings, plan: Option<&RenderPlan>, hardware: bool) {
    let (w, h) = plan.map_or((1920, 1080), |p| (p.output.width, p.output.height));
    let source_rate = plan.map_or(FrameRate::new(30, 1).expect("valid"), |p| p.output.frame_rate);
    field(ui, t!("프레임 크기"), |ui| {
        let mut matched = s.frame_size.is_none();
        if ui.checkbox(&mut matched, t!("소스와 일치")).changed() {
            s.frame_size = if matched { None } else { Some((w, h)) };
        }
        if let Some((fw, fh)) = &mut s.frame_size {
            number(ui, t!("프레임 크기 가로"), DragValue::new(fw).range(16..=8192).speed(2));
            ui.label("×");
            number(ui, t!("프레임 크기 세로"), DragValue::new(fh).range(16..=8192).speed(2));
            // 영상 코덱은 짝수여야 한다(그림 시퀀스와 GIF는 홀수도 된다).
            if s.format.even_size() {
                *fw &= !1;
                *fh &= !1;
            }
        }
    });
    field(ui, t!("프레임 속도"), |ui| {
        let mut matched = s.frame_rate.is_none();
        if ui.checkbox(&mut matched, t!("소스와 일치")).changed() {
            s.frame_rate = if matched { None } else { FrameRate::new(30_000, 1001) };
        }
        if let Some(rate) = &mut s.frame_rate {
            combo(ui, t!("프레임 속도"), rate_text(*rate), None, |ui| {
                for (num, den) in FRAME_RATES {
                    let option = FrameRate::new(num, den).expect("valid");
                    if ui.selectable_label(*rate == option, rate_text(option)).clicked() {
                        *rate = option;
                    }
                }
            });
        } else {
            ui.label(RichText::new(rate_text(source_rate)).color(theme::text_dim()));
        }
    });
    field(ui, t!("필드 순서"), |ui| {
        ui.label(RichText::new(t!("프로그레시브")).color(theme::text_dim()));
    });
    field(ui, t!("종횡비"), |ui| {
        combo(ui, t!("종횡비"), s.pixel_aspect.label(), None, |ui| {
            for aspect in PixelAspect::ALL {
                ui.selectable_value(&mut s.pixel_aspect, aspect, aspect.label());
            }
        });
    });
    if s.supports_alpha() {
        field(ui, t!("알파"), |ui| {
            ui.checkbox(&mut s.alpha, t!("알파 채널 포함"));
        });
        if s.format == Format::Gif {
            field(ui, "", |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(t!(
                            "켜면 GIF 투명도는 켜짐/꺼짐 두 가지입니다. 알파 128 미만은 투명, 128 이상은 불투명."
                        ))
                        .size(11.5)
                        .color(theme::text_dim()),
                    )
                    .wrap(),
                );
            });
        }
    }
    match s.format {
        Format::H264 => h264_fields(ui, s, hardware),
        Format::ProRes => field(ui, t!("프로필"), |ui| {
            combo(ui, t!("프로필"), s.prores.label(), None, |ui| {
                for profile in ProResProfile::ALL {
                    ui.selectable_value(&mut s.prores, profile, profile.label());
                }
            });
        }),
        Format::DnxHr => field(ui, t!("프로필"), |ui| {
            combo(ui, t!("프로필"), s.dnxhr.label(), None, |ui| {
                for profile in DnxhrProfile::ALL {
                    ui.selectable_value(&mut s.dnxhr, profile, profile.label());
                }
            });
        }),
        Format::OpenExr => field(ui, t!("압축"), |ui| {
            combo(ui, t!("압축"), s.exr_compression.label(), None, |ui| {
                for compression in ExrCompression::ALL {
                    ui.selectable_value(&mut s.exr_compression, compression, compression.label());
                }
            });
        }),
        Format::Mjpeg | Format::Jpeg => field(ui, t!("품질"), |ui| {
            number(ui, t!("품질"), DragValue::new(&mut s.quality).range(1..=100));
        }),
        _ => {}
    }
}

/// H.264의 칸들: 프로필, 올 인트라, 레벨, 비트 전송률, 키프레임 간격, 하드웨어 인코딩(`hardware`: 하드웨어
/// 인코더가 있을 때만).
fn h264_fields(ui: &mut Ui, s: &mut ExportSettings, hardware: bool) {
    field(ui, t!("프로필"), |ui| {
        let label = |p: Profile| match p {
            Profile::Baseline => "Baseline",
            Profile::Main => "Main",
            Profile::High => "High",
            Profile::High10 => "High 10",
        };
        combo(ui, t!("프로필"), label(s.profile), None, |ui| {
            for p in [Profile::Baseline, Profile::Main, Profile::High, Profile::High10] {
                let response = ui.selectable_value(&mut s.profile, p, label(p));
                if p == Profile::High10 {
                    response.on_hover_text(t!("10비트 색상"));
                }
            }
        });
    });
    field(ui, t!("올 인트라"), |ui| {
        ui.checkbox(
            &mut s.all_intra,
            t!("모든 프레임을 키프레임으로(편집하기 쉬움, 파일 크기 증가)"),
        );
    });
    field(ui, t!("레벨"), |ui| {
        combo(
            ui,
            t!("레벨"),
            s.level.clone().unwrap_or_else(|| t!("자동").into()),
            None,
            |ui| {
                ui.selectable_value(&mut s.level, None, t!("자동"));
                for level in LEVELS {
                    ui.selectable_value(&mut s.level, Some(level.to_string()), level);
                }
            },
        );
    });
    field(ui, t!("비트 전송률 인코딩"), |ui| {
        let label = |b: BitrateMode| match b {
            BitrateMode::Cbr => "CBR",
            BitrateMode::Vbr1 => t!("VBR, 1패스"),
            BitrateMode::Vbr2 => t!("VBR, 2패스"),
            BitrateMode::Crf => t!("CRF (고정 품질)"),
        };
        combo(ui, t!("비트 전송률 인코딩"), label(s.bitrate), None, |ui| {
            for b in [BitrateMode::Cbr, BitrateMode::Vbr1, BitrateMode::Vbr2, BitrateMode::Crf] {
                ui.selectable_value(&mut s.bitrate, b, label(b));
            }
        });
    });
    if s.bitrate == BitrateMode::Crf {
        field(ui, t!("품질(CRF)"), |ui| {
            ui.add(DragValue::new(&mut s.crf).range(0..=51));
        });
    } else {
        field(ui, t!("목표 비트 전송률"), |ui| match &mut s.target_mbps {
            None => {
                ui.label(
                    RichText::new(tf!("적응형(픽셀당 {bits}비트)", bits = s.adaptive_bits)).color(theme::text_dim()),
                );
                if ui.button(tc!("bitrate", "설정")).clicked() {
                    s.target_mbps = Some(10.0);
                }
            }
            Some(mbps) => {
                ui.add(DragValue::new(mbps).range(0.1..=800.0).speed(0.1).suffix(" Mbps"));
            }
        });
        if s.bitrate != BitrateMode::Cbr
            && let Some(target) = s.target_mbps
        {
            field(ui, t!("최대 비트 전송률"), |ui| {
                let max = s.max_mbps.get_or_insert(target * 1.5);
                ui.add(DragValue::new(max).range(target..=1000.0).speed(0.1).suffix(" Mbps"));
            });
        }
    }
    field(ui, t!("키프레임 간격"), |ui| {
        // 올 인트라면 모든 프레임이 키프레임이다.
        ui.add_enabled_ui(!s.all_intra, |ui| {
            let mut on = s.keyframe_distance.is_some();
            let response = ui.checkbox(&mut on, "");
            let enabled = ui.is_enabled();
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, on, t!("키프레임 간격")));
            if response.changed() {
                s.keyframe_distance = on.then_some(48);
            }
            if let Some(distance) = &mut s.keyframe_distance {
                ui.add(DragValue::new(distance).range(1..=600).suffix(t!(" 프레임")));
            }
        });
    });
    if !hardware {
        return;
    }
    field(ui, t!("하드웨어 인코딩"), |ui| {
        ui.checkbox(&mut s.hardware, t!("가능하면 하드웨어 인코더 사용"))
            .on_hover_text(t!(
                "빠르고 CPU를 거의 쓰지 않습니다. 같은 비트 전송률에서는 화질이 조금 낮을 수 있습니다."
            ));
    });
    if let Some(why) = s.hardware.then(|| s.hardware_declined()).flatten() {
        field(ui, "", |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(tf!("{why}. 이 설정은 소프트웨어 인코더로 내보냅니다.", why))
                        .size(11.5)
                        .color(theme::text_dim()),
                )
                .wrap(),
            );
        });
    }
}

/// 오디오 묶음의 칸들. 소리만 내보내는 형식은 소리를 늘 담고 코덱이 정해져 있다.
fn audio_fields(ui: &mut Ui, s: &mut ExportSettings, source_rate: u32) {
    let audio_only = s.format.is_audio_only();
    if !audio_only {
        field(ui, "", |ui| {
            ui.checkbox(&mut s.export_audio, t!("오디오 내보내기"));
        });
    }
    ui.add_enabled_ui(audio_only || s.export_audio, |ui| {
        field(ui, t!("오디오 형식"), |ui| {
            if audio_only {
                ui.label(RichText::new(s.audio_codec().label()).color(theme::text_dim()));
            } else {
                // 담는 형식이 받지 않는 코덱은 흐리게 보인다.
                let shown = s.audio_codec();
                combo(ui, t!("오디오 형식"), shown.label(), None, |ui| {
                    for codec in AudioCodec::ALL {
                        if option(ui, shown == codec, codec.label(), s.audio_codec_unavailable(codec)) {
                            s.audio_codec = codec;
                        }
                    }
                });
            }
        });
        field(ui, t!("샘플 레이트"), |ui| {
            // 소스와 일치는 실제로 담는 레이트를 보인다(MP3는 96 kHz 소스도 48 kHz로 담는다).
            let source_hz = s.written_rate(source_rate);
            let label = |r: Option<u32>| match r {
                None => tf!("소스와 일치({hz} Hz)", hz = source_hz),
                Some(r) => format!("{r} Hz"),
            };
            combo(ui, t!("샘플 레이트"), label(s.sample_rate), None, |ui| {
                ui.selectable_value(&mut s.sample_rate, None, label(None));
                // 코덱이 담지 못하는 레이트는 흐리게 한다(소스와 일치는 담을 수 있는 레이트로 바꿔 담는다).
                for r in SAMPLE_RATES {
                    if option(
                        ui,
                        s.sample_rate == Some(r),
                        &label(Some(r)),
                        s.sample_rate_unavailable(r),
                    ) {
                        s.sample_rate = Some(r);
                    }
                }
            });
        });
        field(ui, t!("채널"), |ui| {
            combo(ui, t!("채널"), channels_text(s.channel_count()), None, |ui| {
                for channels in [1, 2, 6] {
                    let shown = s.channel_count() == channels;
                    if option(ui, shown, channels_text(channels), s.channels_unavailable(channels)) {
                        s.channels = channels;
                    }
                }
            });
        });
        if matches!(s.audio_codec(), AudioCodec::Aac | AudioCodec::Mp3) {
            field(ui, t!("오디오 비트 전송률"), |ui| {
                combo(
                    ui,
                    t!("오디오 비트 전송률"),
                    format!("{} kbps", s.audio_bitrate_kbps),
                    None,
                    |ui| {
                        for b in AUDIO_BITRATES {
                            ui.selectable_value(&mut s.audio_bitrate_kbps, b, format!("{b} kbps"));
                        }
                    },
                );
            });
        } else {
            // 코덱이 담지 못하는 크기는 흐리게 하고, 지금 크기를 담지 못하면 담을 수 있는 것으로 바꾼다.
            s.sample_size = s.sample_size();
            field(ui, t!("샘플 크기"), |ui| {
                combo(ui, t!("샘플 크기"), s.sample_size.label(), None, |ui| {
                    for size in SampleSize::ALL {
                        if option(ui, s.sample_size == size, size.label(), s.sample_size_unavailable(size)) {
                            s.sample_size = size;
                        }
                    }
                });
            });
        }
        if s.audio_codec() == AudioCodec::Flac {
            field(ui, t!("압축 수준"), |ui| {
                number(ui, t!("압축 수준"), DragValue::new(&mut s.flac_level).range(0..=8));
                ui.label(
                    RichText::new(t!("0 가장 빠름, 8 가장 작음"))
                        .size(11.5)
                        .color(theme::text_dim()),
                );
            });
        }
    });
}

/// 요약의 영상 줄: 크기(픽셀 종횡비), 프레임 속도, 프로그레시브, 형식마다의 것(FilmCraft의 줄을 줄인 것).
fn summary_video(s: &ExportSettings, plan: Option<&RenderPlan>, (w, h): (u32, u32), rate: FrameRate) -> String {
    let (n, d) = s.pixel_aspect.ratio();
    let par = if n == d {
        "1.0".to_string()
    } else {
        format!("{:.2}", f64::from(n) / f64::from(d))
    };
    let detail = match s.format {
        Format::H264 => {
            let bitrate = match (s.bitrate, plan.and_then(|p| s.video_bps(p))) {
                (BitrateMode::Crf, _) | (_, None) => format!("CRF {}", s.crf),
                (b, Some(bps)) => tf!(
                    "{mode}, 목표 {mbps} Mbps",
                    mode = match b {
                        BitrateMode::Cbr => "CBR",
                        BitrateMode::Vbr2 => t!("VBR, 2패스"),
                        _ => t!("VBR, 1패스"),
                    },
                    mbps = format!("{:.1}", bps / 1e6)
                ),
            };
            match (s.profile, s.all_intra) {
                (Profile::High10, true) => tf!("High 10 Intra (10비트), {bitrate}", bitrate),
                (Profile::High10, false) => tf!("High 10 (10비트), {bitrate}", bitrate),
                (_, true) => tf!("모든 프레임 키프레임, {bitrate}", bitrate),
                _ => bitrate,
            }
        }
        Format::ProRes => s.prores.label().to_string(),
        Format::DnxHr => s.dnxhr.label().to_string(),
        Format::Mjpeg | Format::Jpeg => tf!("품질 {quality}", quality = s.quality),
        Format::Dpx => t!("10비트 RGB").to_string(),
        Format::OpenExr => tf!(
            "16비트 half float, 선형, 압축 {compression}",
            compression = s.exr_compression.label()
        ),
        _ => String::new(),
    };
    let mut line = tf!(
        "{w}×{h} ({par}), {rate}, 프로그레시브",
        w,
        h,
        par,
        rate = rate_text(rate)
    );
    if !detail.is_empty() {
        line.push_str(", ");
        line.push_str(&detail);
    }
    if s.keeps_alpha() {
        line.push_str(t!(", 알파 포함"));
    }
    line
}

/// 요약의 오디오 줄: 코덱, 샘플 레이트, 채널.
fn summary_audio(s: &ExportSettings, rate: u32) -> String {
    let codec = match s.audio_codec() {
        AudioCodec::Aac => format!("AAC, {} kbps", s.audio_bitrate_kbps),
        AudioCodec::Mp3 => format!("MP3, {} kbps", s.audio_bitrate_kbps),
        AudioCodec::Pcm => tf!("비압축 {size} PCM", size = s.sample_size().label()),
        AudioCodec::Flac => tf!(
            "FLAC(무손실) {size}, 수준 {level}",
            size = s.sample_size().label(),
            level = s.flac_level
        ),
    };
    format!("{codec}, {rate} Hz, {}", channels_text(s.channel_count()))
}

fn channels_text(channels: u32) -> &'static str {
    match channels {
        1 => t!("모노"),
        6 => "5.1",
        _ => t!("스테레오"),
    }
}
