//! 클립 ▸ 프록시 ▸ 프록시 만들기…·프록시 연결…·프록시 분리와 보기 ▸ 프록시 전환(FilmCraft
//! `crates/engine/src/proxies.rs`, `crates/ui-egui/src/panels/media_dialogs.rs`).
//!
//! - 만들기: 프로젝트 패널에서 고른 동영상마다 원본 옆 `Proxies` 폴더(또는 고른 폴더)에 `<이름>_Proxy.mov`를
//!   하나씩 차례로 쓴다(내보내기와 같은 길: 원본의 프레임 격자 그대로, Rec. 709로 줄여서, 소리 없이). 다 쓰면 한
//!   번의 편집으로 붙인다. 쓰는 동안 상태 표시줄에 보이고 취소할 수 있다(취소하면 다 쓴 것만 붙인다).
//! - 연결: 고른 파일을 검사해 길이(±1프레임)와 프레임 레이트가 원본과 같고 영상이 있으면 붙인다.
//! - 프록시 전환: 모니터가 그림을 프록시에서 읽는다(소리는 원본, 내보내기는 언제나 원본). 설정에 남는다.
//!
//! ```text
//!  원본.mp4 ──(¼, ProRes 422 Proxy)──▶ Proxies/원본_Proxy.mov ──AttachProxies──▶ 항목.proxy
//!  모니터: 그림 ◀── 프록시(원래 크기로 늘림)   소리 ◀── 원본        내보내기 ◀── 원본
//! ```

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText};
use katarina_core::{AssetId, EditCommand, MediaAsset, MediaInfo, MediaKind, RenderPlan};
use katarina_export::{ExportJob, ExportSettings, ExportStatus, Format, ProResProfile, Scaling};
use katarina_i18n::{t, t_dyn, tf, tn};

use super::{KatarinaApp, MessageKind};
use crate::theme;

/// 프록시·변환 형식(FilmCraft `PRESETS`: 프록시는 줄인 크기, 변환은 원래 크기에 소리까지).
struct Preset {
    /// 수집 설정에 남는 이름표.
    id: &'static str,
    label: &'static str,
    format: Format,
    prores: ProResProfile,
    /// 원본 크기를 나누는 수.
    divisor: u32,
    /// 프록시 형식인지(아니면 수집 ▸ 트랜스코딩의 형식).
    proxy: bool,
}

const PRESETS: [Preset; 8] = [
    Preset {
        id: "prores_proxy_quarter",
        label: tn!("ProRes 422 Proxy, ¼ 크기"),
        format: Format::ProRes,
        prores: ProResProfile::Proxy,
        divisor: 4,
        proxy: true,
    },
    Preset {
        id: "prores_proxy_half",
        label: tn!("ProRes 422 Proxy, ½ 크기"),
        format: Format::ProRes,
        prores: ProResProfile::Proxy,
        divisor: 2,
        proxy: true,
    },
    Preset {
        id: "prores_lt_half",
        label: tn!("ProRes 422 LT, ½ 크기"),
        format: Format::ProRes,
        prores: ProResProfile::Lt,
        divisor: 2,
        proxy: true,
    },
    Preset {
        id: "h264_quarter",
        label: tn!("H.264, ¼ 크기"),
        format: Format::H264,
        prores: ProResProfile::Proxy,
        divisor: 4,
        proxy: true,
    },
    Preset {
        id: "h264_half",
        label: tn!("H.264, ½ 크기"),
        format: Format::H264,
        prores: ProResProfile::Proxy,
        divisor: 2,
        proxy: true,
    },
    Preset {
        id: "prores_lt",
        label: tn!("ProRes 422 LT(원래 크기)"),
        format: Format::ProRes,
        prores: ProResProfile::Lt,
        divisor: 1,
        proxy: false,
    },
    Preset {
        id: "prores_hq",
        label: tn!("ProRes 422 HQ(원래 크기)"),
        format: Format::ProRes,
        prores: ProResProfile::Hq,
        divisor: 1,
        proxy: false,
    },
    Preset {
        id: "h264",
        label: tn!("H.264(원래 크기)"),
        format: Format::H264,
        prores: ProResProfile::Proxy,
        divisor: 1,
        proxy: false,
    },
];

/// 수집 설정이 보여 주는 사전 설정(이름표, 보이는 이름): 변환이면 원래 크기 형식, 아니면 프록시 형식.
pub(super) fn presets_for(transcode: bool) -> Vec<(&'static str, &'static str)> {
    PRESETS
        .iter()
        .filter(|p| p.proxy != transcode)
        .map(|p| (p.id, t_dyn(p.label)))
        .collect()
}

/// 이름표의 [`presets_for`] 번호(모르거나 비면 처음 것, FilmCraft의 기본값).
pub(super) fn preset_index(id: &str, transcode: bool) -> usize {
    presets_for(transcode).iter().position(|(p, _)| *p == id).unwrap_or(0)
}

/// 이름표의 사전 설정(모르면 그 종류의 처음 것).
fn preset_by_id(id: &str, transcode: bool) -> usize {
    let wanted = presets_for(transcode)[preset_index(id, transcode)].0;
    PRESETS.iter().position(|p| p.id == wanted).expect("listed above")
}

#[derive(Default)]
pub(super) struct Proxies {
    draft: Option<Draft>,
    job: Option<Job>,
}

/// 프록시 만들기 창의 입력.
struct Draft {
    items: Vec<AssetId>,
    preset: usize,
    /// 비면 원본 옆 `Proxies` 폴더.
    destination: String,
}

/// 프록시(또는 수집 ▸ 트랜스코딩의 변환본) 파일 하나.
struct Task {
    item: AssetId,
    /// 변환본이면 참: 다 쓰면 붙이지 않고 항목이 그 파일을 쓰게 한다.
    replace: bool,
    /// 시작할 때 원본 경로(다 쓴 뒤 다시 연결됐으면 붙이지 않는다).
    source: PathBuf,
    output: PathBuf,
    plan: RenderPlan,
    settings: ExportSettings,
}

/// 차례로 쓰는 작업.
struct Job {
    waiting: VecDeque<Task>,
    current: Option<(Task, ExportJob)>,
    done: Vec<(AssetId, PathBuf, PathBuf, bool)>,
    total: usize,
    /// 멈춘 까닭(오류). 취소면 `None`인 채로 `cancelled`가 켜진다.
    failed: Option<String>,
    cancelled: bool,
}

impl Proxies {
    pub(super) fn is_open(&self) -> bool {
        self.draft.is_some()
    }
}

/// 프록시를 만들 수 있는 항목: 동영상(이미지 시퀀스가 아닌)이고 오프라인이 아니다.
fn makes_proxy(asset: &MediaAsset) -> bool {
    asset.info.kind == MediaKind::Movie
        && asset.info.video.is_some()
        && asset.info.image_sequence.is_none()
        && !asset.offline
}

/// `<dir>/<stem><suffix>.<ext>`(프록시는 `_Proxy`), 있거나 이 작업이 이미 쓰는 이름이면 번호를 붙인다.
fn unique_path(dir: &Path, stem: &str, suffix: &str, ext: &str, taken: &[PathBuf]) -> PathBuf {
    let mut n = 1;
    loop {
        let name = match n {
            1 => format!("{stem}{suffix}.{ext}"),
            n => format!("{stem}{suffix} {n}.{ext}"),
        };
        let path = dir.join(name);
        // 끊어진 바로 가기도 있는 것으로 본다(따라가 쓰지 않게).
        if std::fs::symlink_metadata(&path).is_err() && !taken.contains(&path) {
            return path;
        }
        n += 1;
    }
}

/// 원본 프록시 검사(FilmCraft `check_proxy`): 영상이 있고, 프레임 레이트가 같고, 길이가 한 프레임 안이다. 프록시는
/// 첫 스트림을 그림으로 읽으므로([`MediaAsset::proxied`]) 영상이 첫 스트림이어야 한다.
fn check_proxy(original: &MediaAsset, proxy: &MediaInfo) -> Result<(), String> {
    let name = original.name();
    match &proxy.video {
        None => return Err(t!("프록시에 영상이 없습니다.").into()),
        Some(video) if video.index != 0 => {
            return Err(t!("프록시의 첫 스트림이 영상이 아니어서 쓸 수 없습니다.").into());
        }
        Some(_) => {}
    }
    let (a, b) = (proxy.frame_rate, original.info.frame_rate);
    if a != b {
        return Err(tf!(
            "프록시는 {proxy} fps인데 {name}은(는) {original} fps입니다.",
            proxy = format!("{:.3}", a.as_f64()),
            name,
            original = format!("{:.3}", b.as_f64())
        ));
    }
    if (proxy.frame_count - original.info.frame_count).abs() > 1 {
        return Err(tf!(
            "{file}: 프록시 길이({proxy}초)가 {name}({original}초)과 다릅니다.",
            file = proxy.path.file_name().unwrap_or_default().to_string_lossy(),
            proxy = format!("{:.3}", proxy.frame_count as f64 / a.as_f64()),
            name,
            original = format!("{:.3}", original.info.frame_count as f64 / b.as_f64())
        ));
    }
    Ok(())
}

impl KatarinaApp {
    /// 프록시를 만드는 중인지(테스트가 쓴다).
    pub fn is_making_proxies(&self) -> bool {
        self.proxies.job.is_some()
    }

    /// 보기 ▸ 프록시 전환이 켜져 있는지(테스트가 쓴다).
    pub fn uses_proxies(&self) -> bool {
        self.prefs.proxies
    }

    /// 프로젝트 패널에서 고른 항목들.
    fn chosen(&self) -> impl Iterator<Item = &MediaAsset> {
        self.project
            .assets()
            .iter()
            .filter(|a| self.chosen_assets.contains(&a.id))
    }

    pub(super) fn can_create_proxies(&self) -> bool {
        self.proxies.job.is_none() && self.tools.is_ok() && self.chosen().any(makes_proxy)
    }

    pub(super) fn can_attach_proxy(&self) -> bool {
        self.chosen().any(makes_proxy)
    }

    pub(super) fn can_detach_proxies(&self) -> bool {
        self.chosen().any(|a| a.proxy.is_some())
    }

    pub(super) fn open_create_proxies(&mut self) {
        if !self.can_create_proxies() {
            return;
        }
        let items = self.chosen().filter(|a| makes_proxy(a)).map(|a| a.id).collect();
        self.proxies.draft = Some(Draft {
            items,
            preset: 0,
            destination: String::new(),
        });
    }

    pub(super) fn create_proxies_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.proxies.draft.take() else {
            return;
        };
        let mut done = None;
        let mut browse = false;
        // 대상을 비우면 쓰는 곳: 프로젝트 설정 ▸ 스크래치 디스크 ▸ 캡처 및 생성, 아니면 원본 옆.
        let default_place = self.captured_folder().map_or_else(
            || t!("원본 미디어 옆 Proxies 폴더").to_string(),
            |d| d.display().to_string(),
        );
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("create-proxies"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.label(RichText::new(t!("프록시 만들기")).font(theme::semibold(14.0)).color(theme::text()));
                ui.add_space(6.0);
                ui.label(tf!("클립 {n}개 선택됨.", n = draft.items.len()));
                ui.add_space(4.0);
                ui.label(RichText::new(t!("형식 및 크기")).strong());
                for (i, preset) in PRESETS.iter().enumerate().filter(|(_, p)| p.proxy) {
                    ui.radio_value(&mut draft.preset, i, t_dyn(preset.label));
                }
                ui.add_space(4.0);
                ui.label(RichText::new(t!("대상 위치")).strong());
                ui.horizontal(|ui| {
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut draft.destination)
                            .desired_width(320.0)
                            .hint_text(default_place.as_str()),
                    );
                    field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("대상 위치")));
                    browse = ui.button(t!("찾아보기…")).clicked();
                });
                ui.label(
                    RichText::new(t!(
                        "프록시는 백그라운드에서 생성되어 완료 시 연결됩니다. 내보내기는 항상 원본 해상도 미디어를 사용합니다."
                    ))
                    .color(theme::text_dim()),
                );
                done = super::tracks_dialog::buttons(ui, true);
            });
        if modal.should_close() {
            done = Some(false);
        }
        if browse {
            let start = PathBuf::from(&draft.destination);
            if let Some(folder) = (self.services.pick_export_folder)(&start) {
                draft.destination = folder.to_string_lossy().into_owned();
            }
        }
        match done {
            Some(true) => self.start_proxies(draft),
            Some(false) => {}
            None => self.proxies.draft = Some(draft),
        }
    }

    /// 고른 항목마다(같은 파일은 한 번) 프록시 작업을 짜서 시작한다.
    fn start_proxies(&mut self, draft: Draft) {
        // 대상을 적지 않았으면 프로젝트 설정 ▸ 스크래치 디스크 ▸ 캡처 및 생성, 그것도 없으면 원본 옆(FilmCraft와 같다).
        let destination = Some(PathBuf::from(draft.destination.trim()))
            .filter(|d| !d.as_os_str().is_empty())
            .or_else(|| self.captured_folder());
        let preset = draft.preset.min(PRESETS.len() - 1);
        let (tasks, skipped) = self.media_tasks(&draft.items, preset, destination);
        if tasks.is_empty() {
            self.say(
                MessageKind::Error,
                tf!("프록시를 만들 클립이 없습니다. {skipped}", skipped = skipped.join(" ")),
            );
            return;
        }
        self.enqueue_media_tasks(tasks);
        if !skipped.is_empty() {
            self.say(
                MessageKind::Info,
                tf!("일부는 건너뜁니다: {skipped}", skipped = skipped.join(" ")),
            );
        }
    }

    /// 수집(프로젝트 설정 ▸ 수집 설정): 사전 설정 이름표로 프록시나 변환본을 만든다. 프록시는 대상이 없으면 캡처 및
    /// 생성이나 원본 옆 `Proxies`, 변환본은 대상이 없으면 원본 옆 `Ingested Media`에 쓴다.
    pub(super) fn ingest_media(
        &mut self,
        items: &[AssetId],
        preset: &str,
        transcode: bool,
        destination: Option<PathBuf>,
    ) {
        let index = preset_by_id(preset, transcode);
        let destination = if transcode {
            destination
        } else {
            destination.or_else(|| self.captured_folder())
        };
        let (tasks, skipped) = self.media_tasks(items, index, destination);
        if !tasks.is_empty() {
            self.enqueue_media_tasks(tasks);
        }
        if !skipped.is_empty() {
            self.say(
                MessageKind::Info,
                tf!("수집: 일부는 건너뜁니다: {skipped}", skipped = skipped.join(" ")),
            );
        }
    }

    /// 항목마다(같은 파일은 한 번, 이미 기다리는 파일도 빼고) 파일 하나를 쓸 일을 짠다. (일, 건너뛴 까닭).
    fn media_tasks(
        &self,
        items: &[AssetId],
        preset: usize,
        destination: Option<PathBuf>,
    ) -> (VecDeque<Task>, Vec<String>) {
        let preset_ = &PRESETS[preset];
        let replace = !preset_.proxy;
        let queued: Vec<PathBuf> = self
            .proxies
            .job
            .iter()
            .flat_map(|j| {
                j.waiting
                    .iter()
                    .map(|t| t.output.clone())
                    .chain(j.current.iter().map(|(t, _)| t.output.clone()))
            })
            .collect();
        let mut tasks: VecDeque<Task> = VecDeque::new();
        let mut taken: Vec<PathBuf> = queued;
        let mut skipped: Vec<String> = Vec::new();
        for id in items {
            let Some(asset) = self.project.asset(*id) else { continue };
            let path = asset.info.path.clone();
            if tasks.iter().any(|t| t.source == path) {
                continue;
            }
            if !makes_proxy(asset) || self.project.is_missing(*id) || !path.is_file() {
                skipped.push(tf!("{name}: 파일이 없습니다.", name = asset.name()));
                continue;
            }
            let default = if replace { "Ingested Media" } else { "Proxies" };
            let dir = destination
                .clone()
                .unwrap_or_else(|| path.parent().unwrap_or(Path::new(".")).join(default));
            if let Err(e) = std::fs::create_dir_all(&dir) {
                skipped.push(tf!("{dir}: 폴더를 만들 수 없습니다({e}).", dir = dir.display(), e));
                continue;
            }
            // 원본 그대로(하위 클립 구간, 오프라인, 이미 붙은 프록시 없이) 파일 전체를 쓴다.
            let mut whole = asset.clone();
            whole.subclip = None;
            whole.proxy = None;
            let mut plan = RenderPlan::source(&whole, asset.info.frame_rate);
            let video = asset.info.video.as_ref().expect("checked by makes_proxy");
            let alpha = video.has_alpha();
            let even = |n: u32| (n / preset_.divisor).max(2) & !1;
            let mut settings = ExportSettings::for_format(if alpha { Format::ProRes } else { preset_.format });
            settings.frame_size = Some((even(video.width), even(video.height)));
            settings.scaling = Scaling::Stretch;
            // 프록시는 그림만(소리는 원본에서), 변환본은 원본 대신 쓰므로 소리까지.
            settings.export_audio = replace && asset.info.audio.is_some();
            settings.prores = if alpha { ProResProfile::P4444 } else { preset_.prores };
            // 알파가 있는 원본은 알파를 담는다(ProRes 4444).
            settings.alpha = alpha;
            plan.transparent = alpha;
            let ext = if settings.format == Format::H264 { "mp4" } else { "mov" };
            let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let output = unique_path(&dir, &stem, if replace { "" } else { "_Proxy" }, ext, &taken);
            taken.push(output.clone());
            tasks.push_back(Task {
                item: *id,
                replace,
                source: path,
                output,
                plan,
                settings,
            });
        }
        (tasks, skipped)
    }

    /// 일을 시작한다. 이미 쓰는 중이면 그 뒤에 잇는다.
    fn enqueue_media_tasks(&mut self, tasks: VecDeque<Task>) {
        if let Some(job) = self.proxies.job.as_mut() {
            job.total += tasks.len();
            job.waiting.extend(tasks);
            return;
        }
        let total = tasks.len();
        self.proxies.job = Some(Job {
            waiting: tasks,
            current: None,
            done: Vec::new(),
            total,
            failed: None,
            cancelled: false,
        });
        self.pump_proxies();
    }

    /// 상태 표시줄의 말과 취소 단추의 이름.
    pub(super) fn proxy_status(&self) -> Option<(String, &'static str)> {
        let job = self.proxies.job.as_ref()?;
        let at = job.total - job.waiting.len();
        let transcode = job
            .current
            .as_ref()
            .map(|(t, _)| t.replace)
            .or_else(|| job.waiting.front().map(|t| t.replace))
            .unwrap_or(false);
        Some(if transcode {
            (
                tf!("수집: 트랜스코딩 중… ({at}/{total})", total = job.total, at),
                t!("트랜스코딩 취소"),
            )
        } else {
            (
                tf!("프록시 파일 {total}개 만드는 중… ({at}/{total})", total = job.total, at),
                t!("프록시 만들기 취소"),
            )
        })
    }

    /// 끝난 파일을 받고 다음 파일을 시작한다. 모두 끝나면(또는 멈추면) 다 쓴 것을 붙인다.
    pub(super) fn pump_proxies(&mut self) {
        let Some(job) = self.proxies.job.as_mut() else {
            return;
        };
        if let Some((_, export)) = &job.current {
            match export.status() {
                ExportStatus::Running { .. } => return,
                ExportStatus::Succeeded(output) => {
                    let (task, _) = job.current.take().expect("checked above");
                    job.done.push((task.item, task.source, output, task.replace));
                }
                ExportStatus::Failed(error) => {
                    let (task, _) = job.current.take().expect("checked above");
                    let name = task
                        .source
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    job.failed = Some(format!("{name}: {}", crate::text::export_error(&error)));
                    job.waiting.clear();
                }
                ExportStatus::Cancelled => {
                    job.current = None;
                    job.cancelled = true;
                }
            }
        }
        if job.current.is_none()
            && let Some(task) = job.waiting.pop_front()
        {
            let Ok(tools) = self.tools.as_ref() else {
                return;
            };
            let ctx = self.ctx.clone();
            match ExportJob::start(tools, task.plan.clone(), &task.output, &task.settings, move || {
                ctx.request_repaint()
            }) {
                Ok(export) => {
                    job.current = Some((task, export));
                    return;
                }
                Err(error) => {
                    job.failed = Some(crate::text::export_error(&error));
                    job.waiting.clear();
                }
            }
        }
        if job.current.is_some() || !job.waiting.is_empty() {
            return;
        }
        let job = self.proxies.job.take().expect("checked above");
        // 쓰는 동안 다시 연결한 항목에는 붙이지 않는다(다른 파일에서 만든 것이다).
        let done: Vec<(AssetId, PathBuf, bool)> = job
            .done
            .into_iter()
            .filter(|(item, source, ..)| self.project.asset(*item).is_some_and(|a| a.info.path == *source))
            .map(|(item, _, output, replace)| (item, output, replace))
            .collect();
        let pairs: Vec<(AssetId, PathBuf)> = done.iter().filter(|d| !d.2).map(|(i, o, _)| (*i, o.clone())).collect();
        let attached = pairs.len();
        if attached > 0 {
            self.applied(EditCommand::AttachProxies { pairs }, false);
        }
        // 수집 ▸ 트랜스코딩: 항목이 변환본을 쓰게 한다(파일을 검사해 연결한다).
        let transcoded: Vec<(AssetId, PathBuf)> =
            done.iter().filter(|d| d.2).map(|(i, o, _)| (*i, o.clone())).collect();
        if !transcoded.is_empty() {
            self.link_transcodes(transcoded);
            if attached == 0 && job.failed.is_none() && !job.cancelled {
                return;
            }
        }
        match (job.failed, job.cancelled) {
            (Some(error), _) => self.say(MessageKind::Error, tf!("프록시를 만들지 못했습니다. {error}", error)),
            (None, true) => self.say(
                MessageKind::Info,
                tf!(
                    "프록시 만들기를 취소했습니다. 다 만든 {attached}개는 연결했습니다.",
                    attached
                ),
            ),
            (None, false) => self.say(
                MessageKind::Success,
                tf!("프록시 {attached}개를 만들어 연결했습니다.", attached),
            ),
        }
    }

    /// 상태 표시줄의 취소: 지금 쓰는 파일을 멈춘다(다 쓴 것은 붙인다).
    pub(super) fn cancel_proxies(&mut self) {
        if let Some(job) = self.proxies.job.as_mut() {
            job.waiting.clear();
            job.cancelled = true;
            if let Some((_, export)) = &job.current {
                export.cancel();
            }
        }
        self.pump_proxies();
    }

    /// 창을 닫을 때: 쓰던 파일을 멈추고 지운다(작업을 버리면 내보내기가 취소하고 정리한다).
    pub(super) fn stop_proxies(&mut self) {
        self.proxies.job = None;
    }

    /// 클립 ▸ 프록시 ▸ 프록시 연결…: 고른 첫 동영상에 붙일 파일을 골라 검사한다(가져오기 작업으로).
    pub(super) fn start_attach_proxy(&mut self) {
        let Some(item) = self.chosen().find(|a| makes_proxy(a)).map(|a| a.id) else {
            return;
        };
        self.pause();
        let Some(path) = (self.services.pick_import)() else {
            return;
        };
        self.spawn_import(move |tools, cancel| {
            Some(super::Imported::Proxy(
                item,
                katarina_media::probe_cancellable(tools, &path, cancel),
            ))
        });
    }

    /// 검사한 파일을 원본과 맞춰 보고 붙인다.
    pub(super) fn finish_attach_proxy(&mut self, item: AssetId, info: MediaInfo) {
        let Some(original) = self.project.asset(item) else {
            return;
        };
        match check_proxy(original, &info) {
            Ok(()) => {
                if self.applied(
                    EditCommand::AttachProxies {
                        pairs: vec![(item, info.path)],
                    },
                    false,
                ) {
                    self.say(MessageKind::Success, t!("프록시를 연결했습니다."));
                }
            }
            Err(error) => self.say(MessageKind::Error, error),
        }
    }

    /// 클립 ▸ 프록시 ▸ 프록시 분리.
    pub(super) fn detach_proxies(&mut self) {
        let items: Vec<AssetId> = self.chosen().filter(|a| a.proxy.is_some()).map(|a| a.id).collect();
        self.edit(EditCommand::DetachProxies { items });
    }

    /// 보기 ▸ 프록시 전환: 모든 모니터가 그림을 프록시에서 읽는다. 설정에 남는다.
    pub(super) fn toggle_proxies(&mut self) {
        self.prefs.proxies = !self.prefs.proxies;
        self.save_prefs();
        self.apply_proxies();
    }
}
