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
    BitrateMode, ExportJob, ExportSettings, ExportStatus, Overlay, Picture, Profile, Scaling, write_overlay,
};

use super::{Action, KatarinaApp};
use crate::icons::{self, Icon};
use crate::menu::Command;
use crate::text::{self, smpte};
use crate::theme;

const PRESET: &str = "소스와 일치 – 적응형 높은 비트 전송률";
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
            CaptionExport::None => "없음",
            CaptionExport::Burn => "영상에 자막 새기기",
            CaptionExport::Sidecar => "영상 + 자막 파일(.srt) 따로",
        }
    }
}

/// 내보내는 동안 기억할 자막 일: 번인 그림을 둔 임시 폴더, 사이드카로 쓸 범위.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct CaptionJob {
    pub burned: Option<PathBuf>,
    pub sidecar: Option<(SeqFrame, SeqFrame)>,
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
    /// 사전 설정에서 바꾼 것이 있다(사전 설정이 "사용자 정의"로 보인다).
    pub custom: bool,
    pub range: ExportRange,
    /// 사용자 정의 범위(초).
    pub custom_range: (f64, f64),
    video_open: bool,
    audio_open: bool,
    mux_open: bool,
    captions_open: bool,
    /// 자막 내보내기 옵션.
    pub captions: CaptionExport,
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
            custom: false,
            range: ExportRange::Entire,
            custom_range: (0.0, 0.0),
            video_open: true,
            audio_open: true,
            mux_open: false,
            captions_open: true,
            captions: CaptionExport::default(),
            range_for: None,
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
    if safe.is_empty() { "시퀀스".to_string() } else { safe }
}

fn bytes_text(bytes: u64) -> String {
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

    /// 내보낼 계획: 범위로 자른 시퀀스.
    pub(super) fn export_plan(&self) -> Option<RenderPlan> {
        let plan = self.project.render_plan().ok()?;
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
    fn burn_captions(&self, start: SeqFrame, end: SeqFrame) -> std::io::Result<Option<(PathBuf, Overlay)>> {
        let Some(sequence) = self.project.sequence() else {
            return Ok(None);
        };
        let spans = sequence.caption_spans(start, end);
        if spans.is_empty() {
            return Ok(None);
        }
        let output = sequence.output();
        let mut burner = crate::captions::Burner::default();
        let burned: Vec<(i64, i64, Vec<crate::captions::Burned>)> = spans
            .iter()
            .map(|(a, b, texts)| {
                let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
                (*a, *b, burner.burn(&texts, output.width, output.height))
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

    /// 내보내기가 끝났을 때: 번인 그림을 지우고, 성공했으면 사이드카 SRT를 쓴다. 알릴 말을 돌려준다.
    pub(super) fn finish_captions(&mut self, video: Option<&Path>) -> Option<String> {
        let job = std::mem::take(&mut self.export_captions);
        if let Some(dir) = job.burned {
            let _ = std::fs::remove_dir_all(dir);
        }
        let ((start, end), video, sequence) = (job.sidecar?, video?, self.project.sequence()?);
        let rate = sequence.frame_rate();
        let mut written = Vec::new();
        for (k, track) in sequence.caption_tracks().iter().enumerate() {
            let srt = katarina_core::write_srt_range(track, rate, start, end);
            if srt.is_empty() {
                continue;
            }
            // 첫 자막 트랙은 영상과 같은 이름, 나머지는 트랙 이름을 붙인다. 있는 파일은 덮어쓰지 않는다.
            let path = if k == 0 {
                video.with_extension("srt")
            } else {
                video.with_extension(format!("{}.srt", track.name))
            };
            if path.exists() || std::fs::write(&path, srt).is_err() {
                return Some(format!(
                    "자막 파일을 만들지 못했습니다(이미 있거나 쓸 수 없음): {}",
                    path.display()
                ));
            }
            written.push(path);
        }
        (!written.is_empty()).then(|| format!("자막 파일 {}개를 만들었습니다.", written.len()))
    }

    /// 내보낼 파일 경로.
    pub(super) fn export_destination(&self) -> PathBuf {
        let mut name = file_safe(&self.export_form.file_name);
        if !name.to_lowercase().ends_with(".mp4") {
            name.push_str(".mp4");
        }
        PathBuf::from(&self.export_form.location).join(name)
    }

    pub(super) fn start_export(&mut self) {
        if !self.can_export() {
            return;
        }
        let (Ok(tools), Some(plan)) = (self.tools.clone(), self.export_plan()) else {
            self.say(super::MessageKind::Error, "내보낼 범위가 비어 있습니다.");
            return;
        };
        self.pause();
        let destination = self.export_destination();
        let mut settings = self.export_form.settings.clone();
        let mut captions = CaptionJob::default();
        let span = self.export_span();
        match (self.export_form.captions, span) {
            (CaptionExport::Burn, Some((start, end))) => match self.burn_captions(start, end) {
                Ok(Some((dir, overlay))) => {
                    settings.overlay = Some(overlay);
                    captions.burned = Some(dir);
                }
                Ok(None) => {}
                Err(e) => {
                    self.say(super::MessageKind::Error, format!("자막을 그리지 못했습니다: {e}"));
                    return;
                }
            },
            (CaptionExport::Sidecar, span) => captions.sidecar = span,
            _ => {}
        }
        let ctx = self.ctx.clone();
        match ExportJob::start(&tools, plan, &destination, &settings, move || ctx.request_repaint()) {
            Ok(job) => {
                self.export = Some(job);
                self.export_captions = captions;
                self.message = None;
            }
            Err(error) => {
                if let Some(dir) = captions.burned {
                    let _ = std::fs::remove_dir_all(dir);
                }
                self.say(super::MessageKind::Error, text::export_error(&error));
            }
        }
    }

    pub(super) fn export_page(&mut self, ui: &mut Ui, rect: Rect, actions: &mut Vec<Action>) {
        self.sync_export_form();
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 0.0, theme::APP_BG);
        let left = Rect::from_min_max(rect.min, pos2(rect.left() + 300.0, rect.bottom()));
        let right_w = (rect.width() * 0.4).clamp(360.0, 640.0);
        let right = Rect::from_min_max(pos2(rect.right() - right_w, rect.top()), rect.max);
        let middle = Rect::from_min_max(
            pos2(left.right() + 4.0, rect.top()),
            pos2(right.left() - 4.0, rect.bottom()),
        );
        for r in [left, middle, right] {
            painter.rect_filled(r, 0.0, theme::PANEL_BG);
        }
        if self.project.sequence().is_none() {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "내보낼 시퀀스를 여세요",
                theme::ui(13.0),
                theme::TEXT_FAINT,
            );
            return;
        }

        // 왼쪽: 대상.
        painter.text(
            left.min + vec2(16.0, 22.0),
            Align2::LEFT_CENTER,
            "대상",
            theme::semibold(13.0),
            theme::TEXT,
        );
        let row = Rect::from_min_size(left.min + vec2(8.0, 38.0), vec2(left.width() - 16.0, 26.0));
        painter.rect_filled(row, 4.0, theme::ROW_SELECTED);
        painter.text(
            pos2(row.left() + 12.0, row.center().y),
            Align2::LEFT_CENTER,
            "미디어 파일",
            theme::ui(12.5),
            theme::TEXT,
        );

        let running = self.export.is_some();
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

    /// 가운데: 미디어 파일 설정.
    fn settings_column(&mut self, ui: &mut Ui) {
        let plan = self.project.render_plan().ok();
        let has_captions = self
            .project
            .sequence()
            .is_some_and(|s| s.caption_tracks().iter().any(|t| !t.captions().is_empty()));
        let form = &mut self.export_form;
        let before = form.settings.clone();
        ui.label(
            RichText::new("미디어 파일")
                .font(theme::semibold(14.0))
                .color(theme::TEXT),
        );
        ui.add_space(8.0);
        field(ui, "파일 이름", |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut form.file_name)
                    .hint_text("파일 이름")
                    .desired_width(f32::INFINITY),
            );
        });
        let mut pick = false;
        field(ui, "위치", |ui| {
            pick = ui.button("…").on_hover_text("폴더 고르기").clicked();
            ui.add(
                egui::TextEdit::singleline(&mut form.location)
                    .hint_text("위치")
                    .desired_width(f32::INFINITY),
            );
        });
        if pick && let Some(folder) = (self.services.pick_export_folder)(Path::new(&self.export_form.location)) {
            self.export_form.location = folder.display().to_string();
        }
        let form = &mut self.export_form;
        field(ui, "사전 설정", |ui| {
            let shown = if form.custom { "사용자 정의" } else { PRESET };
            let width = ui.available_width();
            combo(ui, "사전 설정", shown, Some(width), |ui| {
                if ui.selectable_label(!form.custom, PRESET).clicked() {
                    form.settings = ExportSettings {
                        preset: form.settings.preset.clone(),
                        ..ExportSettings::default()
                    };
                    form.custom = false;
                }
            });
        });
        field(ui, "형식", |ui| {
            let width = ui.available_width();
            combo(ui, "형식", "H.264", Some(width), |ui| {
                let _ = ui.selectable_label(true, "H.264");
            });
        });
        ui.add_space(6.0);

        // 비디오.
        let s = &mut form.settings;
        if section(ui, "비디오", &mut form.video_open) {
            let (w, h) = plan
                .as_ref()
                .map_or((1920, 1080), |p| (p.output.width, p.output.height));
            let source_rate = plan
                .as_ref()
                .map_or(FrameRate::new(30, 1).expect("valid"), |p| p.output.frame_rate);
            field(ui, "프레임 크기", |ui| {
                let mut matched = s.frame_size.is_none();
                if ui.checkbox(&mut matched, "소스와 일치").changed() {
                    s.frame_size = if matched { None } else { Some((w, h)) };
                }
                if let Some((fw, fh)) = &mut s.frame_size {
                    ui.add(DragValue::new(fw).range(16..=8192).speed(2));
                    ui.label("×");
                    ui.add(DragValue::new(fh).range(16..=8192).speed(2));
                    // 4:2:0 영상은 짝수여야 한다.
                    *fw &= !1;
                    *fh &= !1;
                }
            });
            field(ui, "프레임 속도", |ui| {
                let mut matched = s.frame_rate.is_none();
                if ui.checkbox(&mut matched, "소스와 일치").changed() {
                    s.frame_rate = if matched { None } else { FrameRate::new(30_000, 1001) };
                }
                if let Some(rate) = &mut s.frame_rate {
                    combo(ui, "프레임 속도", rate_text(*rate), None, |ui| {
                        for (num, den) in FRAME_RATES {
                            let option = FrameRate::new(num, den).expect("valid");
                            if ui.selectable_label(*rate == option, rate_text(option)).clicked() {
                                *rate = option;
                            }
                        }
                    });
                } else {
                    ui.label(RichText::new(rate_text(source_rate)).color(theme::TEXT_DIM));
                }
            });
            field(ui, "필드 순서", |ui| {
                ui.label(RichText::new("프로그레시브").color(theme::TEXT_DIM));
            });
            field(ui, "종횡비", |ui| {
                ui.label(RichText::new("정사각형 픽셀 (1.0)").color(theme::TEXT_DIM));
            });
            field(ui, "프로필", |ui| {
                let label = |p: Profile| match p {
                    Profile::Baseline => "Baseline",
                    Profile::Main => "Main",
                    Profile::High => "High",
                };
                combo(ui, "프로필", label(s.profile), None, |ui| {
                    for p in [Profile::Baseline, Profile::Main, Profile::High] {
                        ui.selectable_value(&mut s.profile, p, label(p));
                    }
                });
            });
            field(ui, "레벨", |ui| {
                combo(
                    ui,
                    "레벨",
                    s.level.clone().unwrap_or_else(|| "자동".into()),
                    None,
                    |ui| {
                        ui.selectable_value(&mut s.level, None, "자동");
                        for level in LEVELS {
                            ui.selectable_value(&mut s.level, Some(level.to_string()), level);
                        }
                    },
                );
            });
            field(ui, "비트 전송률 인코딩", |ui| {
                let label = |b: BitrateMode| match b {
                    BitrateMode::Cbr => "CBR",
                    BitrateMode::Vbr1 => "VBR, 1패스",
                    BitrateMode::Vbr2 => "VBR, 2패스",
                    BitrateMode::Crf => "CRF (고정 품질)",
                };
                combo(ui, "비트 전송률 인코딩", label(s.bitrate), None, |ui| {
                    for b in [BitrateMode::Cbr, BitrateMode::Vbr1, BitrateMode::Vbr2, BitrateMode::Crf] {
                        ui.selectable_value(&mut s.bitrate, b, label(b));
                    }
                });
            });
            if s.bitrate == BitrateMode::Crf {
                field(ui, "품질(CRF)", |ui| {
                    ui.add(DragValue::new(&mut s.crf).range(0..=51));
                });
            } else {
                field(ui, "목표 비트 전송률", |ui| match &mut s.target_mbps {
                    None => {
                        ui.label(RichText::new("적응형(픽셀당 0.2비트)").color(theme::TEXT_DIM));
                        if ui.button("설정").clicked() {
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
                    field(ui, "최대 비트 전송률", |ui| {
                        let max = s.max_mbps.get_or_insert(target * 1.5);
                        ui.add(DragValue::new(max).range(target..=800.0).speed(0.1).suffix(" Mbps"));
                    });
                }
            }
            field(ui, "키프레임 간격", |ui| {
                let mut on = s.keyframe_distance.is_some();
                let response = ui.checkbox(&mut on, "");
                response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, "키프레임 간격"));
                if response.changed() {
                    s.keyframe_distance = on.then_some(48);
                }
                if let Some(distance) = &mut s.keyframe_distance {
                    ui.add(DragValue::new(distance).range(1..=600).suffix(" 프레임"));
                }
            });
        }

        // 오디오.
        if section(ui, "오디오", &mut form.audio_open) {
            let source_rate = plan.as_ref().map_or(48_000, |p| p.sample_rate);
            field(ui, "", |ui| {
                ui.checkbox(&mut s.export_audio, "오디오 내보내기");
            });
            ui.add_enabled_ui(s.export_audio, |ui| {
                field(ui, "오디오 형식", |ui| {
                    combo(ui, "오디오 형식", "AAC", None, |ui| {
                        let _ = ui.selectable_label(true, "AAC");
                    });
                });
                field(ui, "샘플 레이트", |ui| {
                    let label = |r: Option<u32>| match r {
                        None => format!("소스와 일치({source_rate} Hz)"),
                        Some(r) => format!("{r} Hz"),
                    };
                    combo(ui, "샘플 레이트", label(s.sample_rate), None, |ui| {
                        ui.selectable_value(&mut s.sample_rate, None, label(None));
                        for r in SAMPLE_RATES {
                            ui.selectable_value(&mut s.sample_rate, Some(r), label(Some(r)));
                        }
                    });
                });
                field(ui, "채널", |ui| {
                    combo(
                        ui,
                        "채널",
                        if s.channels == 1 { "모노" } else { "스테레오" },
                        None,
                        |ui| {
                            ui.selectable_value(&mut s.channels, 1, "모노");
                            ui.selectable_value(&mut s.channels, 2, "스테레오");
                        },
                    );
                });
                field(ui, "오디오 비트 전송률", |ui| {
                    combo(
                        ui,
                        "오디오 비트 전송률",
                        format!("{} kbps", s.audio_bitrate_kbps),
                        None,
                        |ui| {
                            for b in AUDIO_BITRATES {
                                ui.selectable_value(&mut s.audio_bitrate_kbps, b, format!("{b} kbps"));
                            }
                        },
                    );
                });
            });
        }

        if section(ui, "멀티플렉서", &mut form.mux_open) {
            field(ui, "멀티플렉서", |ui| {
                ui.label(RichText::new("MP4").color(theme::TEXT_DIM));
            });
        }
        if section(ui, "자막", &mut form.captions_open) {
            if !has_captions {
                ui.label(
                    RichText::new("시퀀스에 자막 트랙이 없습니다.")
                        .size(11.5)
                        .color(theme::TEXT_DIM),
                );
            }
            field(ui, "내보내기 옵션", |ui| {
                let width = ui.available_width();
                combo(ui, "내보내기 옵션", form.captions.name(), Some(width), |ui| {
                    for option in [CaptionExport::None, CaptionExport::Burn, CaptionExport::Sidecar] {
                        ui.selectable_value(&mut form.captions, option, option.name());
                    }
                });
            });
            if form.captions == CaptionExport::Sidecar {
                field(ui, "파일 형식", |ui| {
                    ui.label(RichText::new("SubRip 자막 (.srt)").color(theme::TEXT_DIM));
                });
            }
        }
        if form.settings != before {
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
        let picture = vec2(ow as f32, oh.max(1) as f32);
        let scale = (area.width() / picture.x).min(area.height() / picture.y);
        let frame = Rect::from_center_size(area.center(), picture * scale);
        if let Some(texture) = &self.texture {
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
            theme::TIMECODE,
        );
        y += 20.0;
        let bar = Rect::from_min_size(pos2(area.left(), y), vec2(area.width(), 14.0));
        painter.hline(bar.x_range(), bar.center().y, Stroke::new(2.0, theme::SEPARATOR));
        if total > 0 {
            let x = bar.left() + bar.width() * at as f32 / total as f32;
            painter.circle_filled(pos2(x, bar.center().y), 5.0, theme::PLAYHEAD);
            let response = ui.interact(bar, egui::Id::unique("export-scrub"), Sense::click_and_drag());
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, "재생 헤드"));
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
            (Icon::GoToIn, Command::GoToIn, "시작 표시로 이동"),
            (Icon::StepBack, Command::StepBack, "1프레임 뒤로"),
            (
                if self.playing() { Icon::Pause } else { Icon::Play },
                Command::PlayStop,
                "재생/정지",
            ),
            (Icon::StepForward, Command::StepForward, "1프레임 앞으로"),
            (Icon::GoToOut, Command::GoToOut, "끝 표시로 이동"),
        ];
        let start = area.center().x - (5.0 * 28.0 + 4.0 * 4.0) / 2.0;
        for (k, (icon, command, tip)) in buttons.into_iter().enumerate() {
            let r = Rect::from_min_size(pos2(start + k as f32 * 32.0, y), vec2(28.0, 28.0));
            let response = ui
                .interact(r, egui::Id::unique(("export-transport", k)), Sense::click())
                .on_hover_text(tip);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
            if response.hovered() {
                painter.rect_filled(r, 4.0, theme::HOVER);
            }
            icons::paint(&painter, r.shrink(5.0), icon, theme::TEXT_DIM);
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
        let running = self.export.is_some();
        rows.add_enabled_ui(!running, |ui| {
            let form = &mut self.export_form;
            field(ui, "범위", |ui| {
                let label = |r: ExportRange| match r {
                    ExportRange::Entire => "전체 소스",
                    ExportRange::InOut => "소스 시작/끝",
                    ExportRange::Custom => "사용자 정의",
                };
                combo(ui, "범위", label(form.range), Some(140.0), |ui| {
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
                        RichText::new(format!("{}프레임 ({seconds:.2}초)", plan.total_frames)).color(theme::TEXT_DIM),
                    );
                }
            });
            if form.range == ExportRange::Custom {
                let length = total as f64 / rate.as_f64();
                field(ui, "", |ui| {
                    ui.label("시작");
                    ui.add(
                        DragValue::new(&mut form.custom_range.0)
                            .range(0.0..=length)
                            .speed(0.05)
                            .suffix("초"),
                    );
                    ui.label("끝");
                    ui.add(
                        DragValue::new(&mut form.custom_range.1)
                            .range(0.0..=length)
                            .speed(0.05)
                            .suffix("초"),
                    );
                });
            }
            field(ui, "비율 조정", |ui| {
                let label = |s: Scaling| match s {
                    Scaling::Fit => "맞춤 비율",
                    Scaling::Fill => "채우기 비율",
                    Scaling::Stretch => "늘려서 채우기",
                };
                let s = &mut form.settings.scaling;
                combo(ui, "비율 조정", label(*s), None, |ui| {
                    for option in [Scaling::Fit, Scaling::Fill, Scaling::Stretch] {
                        ui.selectable_value(s, option, label(option));
                    }
                });
            });
        });
        rows.add_space(6.0);
        // 요약.
        let destination = self.export_destination();
        let s = &self.export_form.settings;
        let video_line = format!(
            "{ow}×{oh} (1.0), {}, 프로그레시브, {}",
            rate_text(out_rate),
            match (s.bitrate, plan.as_ref().and_then(|p| s.video_bps(p))) {
                (BitrateMode::Crf, _) | (_, None) => format!("CRF {}", s.crf),
                (b, Some(bps)) => format!(
                    "{}, 목표 {:.1} Mbps",
                    match b {
                        BitrateMode::Cbr => "CBR",
                        BitrateMode::Vbr2 => "VBR, 2패스",
                        _ => "VBR, 1패스",
                    },
                    bps / 1e6
                ),
            }
        );
        let audio_line = if s.export_audio && plan.as_ref().is_some_and(|p| p.has_audio()) {
            format!(
                "AAC, {} kbps, {} Hz, {}",
                s.audio_bitrate_kbps,
                plan.as_ref().map_or(48_000, |p| s.audio_rate(p)),
                if s.channels == 1 { "모노" } else { "스테레오" }
            )
        } else {
            "오디오 없음".to_string()
        };
        let source_line = format!(
            "시퀀스, {}×{}, {}, {} Hz",
            sequence.output().width,
            sequence.output().height,
            rate_text(rate),
            sequence.sample_rate()
        );
        let range_line = plan.as_ref().map_or_else(
            || "범위가 비어 있습니다".to_string(),
            |p| format!("범위 ({:.2}초)", p.total_frames as f64 / rate.as_f64()),
        );
        egui::Frame::new()
            .fill(theme::FIELD_BG)
            .corner_radius(CornerRadius::same(4))
            .inner_margin(10.0)
            .show(&mut rows, |ui| {
                ui.set_width(ui.available_width());
                for (name, value) in [
                    ("출력", destination.display().to_string()),
                    ("", "H.264, MP4".to_string()),
                    ("", video_line),
                    ("", audio_line),
                    ("소스", source_line),
                    ("", range_line),
                ] {
                    ui.horizontal(|ui| {
                        super::panels::cell(ui, 48.0, RichText::new(name).size(11.5).color(theme::TEXT_DIM));
                        ui.add(egui::Label::new(RichText::new(value).size(11.5).color(theme::TEXT)).truncate());
                    });
                }
            });
        if let Some(bytes) = plan.as_ref().and_then(|p| s.estimated_bytes(p)) {
            rows.add_space(4.0);
            rows.label(
                RichText::new(format!("예상 파일 크기: {}", bytes_text(bytes)))
                    .size(11.5)
                    .color(theme::TEXT_DIM),
            );
        }

        // 내보내기 단추(진행 중이면 취소).
        let button = Rect::from_min_size(pos2(column.right() - 120.0, column.bottom() - 44.0), vec2(104.0, 30.0));
        let running = matches!(
            self.export.as_ref().map(ExportJob::status),
            Some(ExportStatus::Running { .. })
        );
        let enabled = running || (self.can_export() && plan.is_some());
        let label = if running { "취소" } else { "내보내기" };
        let response = ui.interact(button, egui::Id::unique("export-button"), Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
        let fill = match (running, enabled, response.hovered()) {
            (true, _, _) => theme::DANGER,
            (false, false, _) => theme::PRESSED,
            (false, true, true) => Color32::from_rgb(0x3f, 0x7c, 0xe8),
            (false, true, false) => theme::ACCENT,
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

/// 목록 단추. 화면 읽기에는 칸 이름으로 알린다.
fn combo(
    ui: &mut Ui,
    name: &str,
    selected: impl Into<egui::WidgetText>,
    width: Option<f32>,
    add: impl FnOnce(&mut Ui),
) {
    let mut combo = ComboBox::from_id_salt(("export", name)).selected_text(selected);
    if let Some(width) = width {
        combo = combo.width(width);
    }
    let response = combo.show_ui(ui, add).response;
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, ui.is_enabled(), name));
}

/// 이름 칸(132)과 값 칸 한 줄.
fn field(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        super::panels::cell(ui, LABEL_W, RichText::new(name).size(12.0).color(theme::TEXT_DIM));
        add(ui);
    });
}

/// 접히는 묶음의 머리(22, 꺾쇠와 굵은 글자). 펼쳐져 있으면 `true`.
fn section(ui: &mut Ui, title: &str, open: &mut bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, *open, title));
    if response.hovered() {
        ui.painter().rect_filled(rect, 4.0, theme::HOVER);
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
        .add(egui::Shape::convex_polygon(points, theme::TEXT_DIM, Stroke::NONE));
    ui.painter().text(
        pos2(rect.left() + 20.0, rect.center().y),
        Align2::LEFT_CENTER,
        title,
        theme::semibold(12.0),
        theme::TEXT,
    );
    if response.clicked() {
        *open = !*open;
    }
    *open
}
