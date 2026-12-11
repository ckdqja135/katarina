//! 기본 사운드 패널(창 ▸ 기본 사운드, FilmCraft `crates/ui-egui/src/panels/essential_sound.rs`).
//!
//! ```text
//!  찾아보기  편집
//!            ‾‾‾‾
//!  클립 이름
//!  (말풍선) 대화                [오디오 유형 지우기]
//!  사전 설정:
//!  [(기본값)                 v] (저장) (휴지통)
//!  ────────────────────────────────────────
//!  >  라우드니스                        (=o)
//!  v  복구                              (=o)
//!     (o=) 노이즈 감소
//!          ──────o──────────────   5.0
//!     ...
//!  ────────────────────────────────────────
//!  (o=) 클립 볼륨                    0.0 dB
//!       ─────────────o─────
//!  (o=) 음소거
//! ```
//!
//! - **찾아보기**: 유형마다 사전 설정 목록. 누르면 고른 오디오 클립들에 적용하고 그 유형으로 바꾼다.
//! - **편집**: 고른 오디오 클립(연결 클립 포함)의 유형이 하나면 그 구역들, 아니면 유형 단추 넷. 패널은 첫 클립의 설정을
//!   보이고, 바꾸면 고른 클립 모두에 같은 값을 쓴다(기본 사운드 편집 하나). 슬라이더를 끄는 동안은 작업 내역 한 단계다.
//! - 꺼진 구역은 흐리게 그리고 누름을 받지 않는다(자동 일치는 예외: 라우드니스를 켠다).
//! - 잔향 감소는 효과가 없어 줄이 없다([`katarina_core::essential`]).
//! - 자동 일치와 키프레임 생성은 작업 스레드에서 FFmpeg로 소리를 읽어 재고, 다 재면 한 단계로 쓴다.
//! - 사용자 사전 설정은 설정 파일 옆 `essential-sound-presets.json`에 둔다. 내장 이름은 쓸 수 없고 같은 이름은 바꾼다.
//!   지우기는 작업 내역에 남지 않는다(FilmCraft와 같다).
//! - 구역의 펼침은 화면 상태라 유형을 바꿔도 남는다.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use eframe::egui::{self, Align2, Color32, Painter, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use katarina_core::essential::{EQ_PRESETS, REVERB_PRESETS, SoundPreset, builtin_presets, is_builtin_name};
use katarina_core::{AudioType, ClipId, EditCommand, EditError, EssentialSound, Section, Setting, SlotId};
use katarina_i18n::{t, t_dyn, tf};
use katarina_media::decode::{ducking_envelope, integrated_loudness};
use serde::{Deserialize, Serialize};

use super::{Action, KatarinaApp, MessageKind};
use crate::icons::{self, Icon};
use crate::theme;

const PAD: f32 = 14.0;
const FOOTER_H: f32 = 86.0;
/// 켜기 단추의 색(FilmCraft `switch_fill`·`switch_knob`·`switch_border`).
const SWITCH_FILL: Color32 = Color32::from_gray(212);
const SWITCH_KNOB: Color32 = Color32::from_gray(29);
const SWITCH_BORDER: Color32 = Color32::from_gray(138);
/// 꺼진 슬라이더의 줄과 손잡이.
const SLIDER_OFF_TRACK: Color32 = Color32::from_gray(74);
const SLIDER_OFF_KNOB: Color32 = Color32::from_gray(106);
/// 단추의 테두리와 올린 바탕.
const BUTTON_BORDER: Color32 = Color32::from_gray(75);
const BUTTON_HOVER: Color32 = Color32::from_gray(42);

/// 설정 폴더 안의 사용자 사전 설정 파일 이름과 형식.
pub(super) const PRESETS_FILE: &str = "essential-sound-presets.json";
const FILE_FORMAT: &str = "katarina.essential-sound-presets";

/// 파일에 남기는 사용자 사전 설정 하나.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct UserPreset {
    name: String,
    settings: EssentialSound,
}

#[derive(Serialize, Deserialize)]
struct PresetFile {
    format: String,
    version: u32,
    presets: Vec<UserPreset>,
}

/// 사용자 사운드 사전 설정과 그것을 남기는 파일(`None`이면 남기지 않는다: 테스트).
#[derive(Debug, Default)]
pub(super) struct UserPresets {
    list: Vec<UserPreset>,
    file: Option<PathBuf>,
    /// 원래 파일을 읽지 못했고 사본도 남기지 못했다: 그 파일을 덮어쓰지 않는다.
    keep_file: bool,
}

impl UserPresets {
    /// `file`에서 읽는다. 없거나 읽을 수 없으면 비어 있고, 읽을 수 없는 파일은 덮어쓰기 전에 사본(`.bak`)을
    /// 남긴다([`crate::prefs::read_user_file`]).
    pub(super) fn load(file: Option<PathBuf>) -> Self {
        let parse = |bytes: &[u8]| {
            serde_json::from_slice::<PresetFile>(bytes)
                .map_err(|e| e.to_string())
                .and_then(|f| {
                    (f.format == FILE_FORMAT)
                        .then_some(f.presets)
                        .ok_or_else(|| format!("not a sound preset file ({})", f.format))
                })
        };
        let (list, writable) = file
            .as_deref()
            .map_or((None, true), |path| crate::prefs::read_user_file(path, parse));
        Self {
            list: list.unwrap_or_default(),
            file,
            keep_file: !writable,
        }
    }

    /// 임시 파일에 쓴 뒤 바꿔치기한다.
    fn persist(&self) -> Result<(), String> {
        let Some(path) = &self.file else { return Ok(()) };
        if self.keep_file {
            return Err(tf!(
                "사전 설정 파일을 읽지 못해 덮어쓰지 않았습니다: {path}",
                path = path.display()
            ));
        }
        let write = || -> std::io::Result<()> {
            if let Some(folder) = path.parent() {
                fs::create_dir_all(folder)?;
            }
            let file = PresetFile {
                format: FILE_FORMAT.into(),
                version: 1,
                presets: self.list.clone(),
            };
            let temp = path.with_extension("json.tmp");
            fs::write(&temp, serde_json::to_string_pretty(&file).expect("presets serialize"))?;
            fs::rename(&temp, path)
        };
        write().map_err(|e| tf!("사전 설정 파일을 쓰지 못했습니다: {e}", e))
    }

    /// `settings`를 `name`으로 저장한다(잰 라우드니스·클립 볼륨·음소거는 담지 않는다). 내장 이름은 거부하고, 같은 유형의
    /// 같은 이름(대소문자 무시)은 바꾼다. 저장한 이름을 돌려준다.
    fn save(&mut self, name: &str, settings: &EssentialSound) -> Result<String, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err(t!("사전 설정 이름을 입력하세요.").into());
        }
        if is_builtin_name(settings.kind, name) {
            return Err(tf!("“{name}”은(는) 내장 사전 설정의 이름입니다.", name));
        }
        let kind = settings.kind;
        self.list
            .retain(|u| !(u.settings.kind == kind && u.name.to_lowercase() == name.to_lowercase()));
        self.list.push(UserPreset {
            name: name.to_string(),
            settings: settings.for_preset(name),
        });
        self.persist()?;
        Ok(name.to_string())
    }

    /// 사용자 사전 설정을 지운다. 없으면 `false`.
    fn remove(&mut self, kind: AudioType, name: &str) -> Result<bool, String> {
        let before = self.list.len();
        self.list.retain(|u| !(u.settings.kind == kind && u.name == name));
        if self.list.len() == before {
            return Ok(false);
        }
        self.persist()?;
        Ok(true)
    }

    /// 내장 사전 설정 뒤에 사용자 사전 설정.
    fn all(&self) -> Vec<SoundPreset> {
        let mut all = builtin_presets();
        all.extend(self.list.iter().map(|u| SoundPreset {
            name: u.name.clone(),
            settings: u.settings.clone(),
            builtin: false,
        }));
        all
    }
}

/// 진행 중인 분석(자동 일치나 더킹): 다 재면 쓸 편집을 받는다.
struct Job {
    matching: bool,
    result: Receiver<Result<EditCommand, String>>,
}

/// 패널의 화면 상태와 사용자 사전 설정.
pub(super) struct SoundUi {
    /// 찾아보기 탭(아니면 편집 탭, 처음에는 편집).
    browse: bool,
    /// 구역마다 펼침(없으면 기본).
    open: HashMap<Section, bool>,
    /// 사전 설정 이름 칸(저장 단추를 누른 뒤).
    draft: Option<String>,
    presets: UserPresets,
    job: Option<Job>,
    /// 켜면 분석하는 FFmpeg를 끝낸다(앱을 닫을 때).
    cancel: Arc<AtomicBool>,
}

impl SoundUi {
    pub(super) fn new(presets_file: Option<PathBuf>) -> Self {
        Self {
            browse: false,
            open: HashMap::new(),
            draft: None,
            presets: UserPresets::load(presets_file),
            job: None,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    fn is_open(&self, section: Section) -> bool {
        self.open.get(&section).copied().unwrap_or(section.open_by_default())
    }
}

impl Drop for SoundUi {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

/// 그리는 동안 모은 할 일(그린 뒤에 처리한다).
enum Do {
    /// 설정 하나. `drag`면 (끄는 중, 첫 변경).
    Set(Setting, Option<bool>),
    Type(AudioType),
    Clear,
    Preset(Box<EssentialSound>),
    SavePreset(String),
    DeletePreset(AudioType, String),
    Match,
    Duck,
    Twirl(Section, bool),
    Tab(bool),
    Draft(Option<String>),
}

impl KatarinaApp {
    /// 기본 사운드가 다루는 클립: 고른 클립(연결 클립 포함) 가운데 잠기지 않은 오디오 트랙의 것.
    fn sound_targets(&self) -> Vec<ClipId> {
        self.project
            .sequence()
            .map(|s| s.essential_targets(self.project.selection()))
            .unwrap_or_default()
    }

    /// 다 잰 분석이 있으면 그 편집을 한다.
    pub(super) fn poll_sound_analysis(&mut self, actions: &mut Vec<Action>) {
        let Some(job) = &self.sound.job else { return };
        match job.result.try_recv() {
            Ok(Ok(command)) => {
                self.sound.job = None;
                actions.push(Action::Edit(Box::new(command)));
            }
            Ok(Err(error)) => {
                self.sound.job = None;
                if error != "cancelled" {
                    log::warn!("essential sound analysis failed: {error}");
                    self.say(MessageKind::Error, t!("소리를 분석하지 못했습니다."));
                }
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => self.sound.job = None,
        }
    }

    /// 라우드니스 자동 일치: 클립마다 자신의 소리를 재고 목표까지의 게인을 한 단계로 쓴다.
    fn start_auto_match(&mut self, clips: &[ClipId]) {
        let probes = self.project.loudness_probes(clips, None);
        if probes.is_empty() {
            self.say_edit_error(EditError::NothingToMatch);
            return;
        }
        let at = self.project.playhead();
        self.start_job(true, move |tools, cancel| {
            let mut matches = Vec::new();
            for probe in &probes {
                let lufs = integrated_loudness(tools, &probe.plan, probe.mono, cancel)?;
                matches.extend(probe.result(lufs));
            }
            Ok(EditCommand::MatchLoudness { matches, at })
        });
    }

    /// 더킹 키프레임 생성: 트리거 소리의 포락선에서 볼륨 키프레임을 만든다.
    fn start_ducking(&mut self, clips: &[ClipId]) {
        let probes = match self.project.duck_probes(clips) {
            Ok(probes) => probes,
            Err(error) => {
                self.say_edit_error(error);
                return;
            }
        };
        self.start_job(false, move |tools, cancel| {
            let mut keys = Vec::new();
            for probe in &probes {
                keys.push(probe.keys(&ducking_envelope(tools, probe, cancel)?));
            }
            Ok(EditCommand::GenerateDucking { keys })
        });
    }

    fn start_job(
        &mut self,
        matching: bool,
        work: impl FnOnce(&katarina_media::FfmpegTools, &AtomicBool) -> Result<EditCommand, String> + Send + 'static,
    ) {
        let Ok(tools) = self.tools.clone() else {
            self.say(MessageKind::Error, t!("FFmpeg를 찾지 못해 소리를 분석할 수 없습니다."));
            return;
        };
        let (tx, rx) = mpsc::channel();
        let (ctx, cancel) = (self.ctx.clone(), self.sound.cancel.clone());
        thread::spawn(move || {
            let _ = tx.send(work(&tools, &cancel));
            ctx.request_repaint();
        });
        self.sound.job = Some(Job { matching, result: rx });
    }

    fn say_edit_error(&mut self, error: EditError) {
        if let Some(message) = crate::text::edit_error(&error) {
            self.say(MessageKind::Error, message);
        }
    }

    /// 지금 설정을 사용자 사전 설정으로 저장하고, 그 유형인 고른 클립들이 그 이름을 보이게 한다.
    fn save_sound_preset(&mut self, name: &str, settings: &EssentialSound, actions: &mut Vec<Action>) {
        match self.sound.presets.save(name, settings) {
            Ok(name) => actions.push(Action::Edit(Box::new(EditCommand::NameSoundPreset {
                clips: self.sound_targets(),
                kind: settings.kind,
                name,
            }))),
            Err(message) => self.say(MessageKind::Error, message),
        }
    }
}

/// 기본 사운드 패널.
pub(super) fn show(app: &mut KatarinaApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, 0.0, theme::panel_bg());
    let targets = app.sound_targets();
    let clips: Vec<katarina_core::Clip> = app
        .project
        .sequence()
        .map(|s| {
            targets
                .iter()
                .filter_map(|id| s.clip(*id).map(|(_, c)| c.clone()))
                .collect()
        })
        .unwrap_or_default();
    let mut todo: Vec<Do> = Vec::new();

    // 찾아보기 | 편집.
    let mut x = rect.left() + PAD;
    let ty = rect.top() + 16.0;
    for (browse, name) in [(true, t!("찾아보기")), (false, t!("편집"))] {
        let galley = ui
            .painter()
            .layout_no_wrap(name.to_string(), theme::ui(12.5), theme::text());
        let r = Rect::from_min_size(pos2(x, ty - 9.0), vec2(galley.size().x, 20.0));
        let response = ui.interact(r, egui::Id::unique(("sound-tab", name)), Sense::click());
        let active = app.sound.browse == browse;
        // 위 막대의 작업 화면 탭("편집")과 구별되는 이름.
        response
            .widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, active, tf!("기본 사운드 {name}", name)));
        let color = if active || response.hovered() {
            theme::text()
        } else {
            theme::text_dim()
        };
        ui.painter()
            .text(pos2(x, ty), Align2::LEFT_CENTER, name, theme::ui(12.5), color);
        if active {
            ui.painter().line_segment(
                [pos2(x, ty + 10.0), pos2(x + galley.size().x, ty + 10.0)],
                Stroke::new(1.5, theme::text()),
            );
        }
        if response.clicked() {
            todo.push(Do::Tab(browse));
        }
        x += galley.size().x + 22.0;
    }
    let body = Rect::from_min_max(pos2(rect.left(), rect.top() + 32.0), rect.max);
    let presets = app.sound.presets.all();
    if app.sound.browse {
        browse(ui, body, &presets, !clips.is_empty(), &mut todo);
    } else {
        edit(app, ui, body, &clips, &presets, &mut todo);
    }

    // 할 일.
    for item in todo {
        match item {
            Do::Tab(browse) => app.sound.browse = browse,
            Do::Twirl(section, open) => {
                app.sound.open.insert(section, open);
            }
            Do::Draft(draft) => app.sound.draft = draft,
            Do::Set(setting, drag) => {
                let command = EditCommand::SetEssential {
                    clips: targets.clone(),
                    setting,
                    at: app.project.playhead(),
                };
                actions.push(match drag {
                    Some(first) => Action::EditDrag(Box::new(command), first),
                    None => Action::Edit(Box::new(command)),
                });
            }
            Do::Type(kind) => actions.push(Action::Edit(Box::new(EditCommand::SetAudioType {
                clips: targets.clone(),
                kind,
                at: app.project.playhead(),
            }))),
            Do::Clear => actions.push(Action::Edit(Box::new(EditCommand::ClearAudioType {
                clips: targets.clone(),
                at: app.project.playhead(),
            }))),
            Do::Preset(preset) => actions.push(Action::Edit(Box::new(EditCommand::ApplySoundPreset {
                clips: targets.clone(),
                preset,
                at: app.project.playhead(),
            }))),
            Do::SavePreset(name) => {
                if let Some(settings) = clips.iter().find_map(|c| c.essential.clone()) {
                    app.save_sound_preset(&name, &settings, actions);
                }
            }
            Do::DeletePreset(kind, name) => {
                if let Err(message) = app.sound.presets.remove(kind, &name) {
                    app.say(MessageKind::Error, message);
                }
            }
            Do::Match => app.start_auto_match(&targets),
            Do::Duck => app.start_ducking(&targets),
        }
    }
}

// ------------------------------------------------------------------------------------- 찾아보기

fn browse(ui: &mut Ui, rect: Rect, presets: &[SoundPreset], any: bool, todo: &mut Vec<Do>) {
    let inner = rect.shrink2(vec2(PAD, 4.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).id_salt("sound-browse"));
    child.set_clip_rect(inner.intersect(ui.clip_rect()));
    egui::ScrollArea::vertical()
        .id_salt("sound-browse-scroll")
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            ui.set_max_width(ui.available_width() - 10.0);
            if !any {
                ui.label(
                    egui::RichText::new(t!("오디오 클립을 선택한 뒤 사전 설정을 클릭해 적용합니다."))
                        .color(theme::text_faint())
                        .size(11.5),
                );
            }
            for kind in AudioType::ALL {
                ui.add_space(8.0);
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
                type_icon(
                    ui.painter(),
                    Rect::from_center_size(pos2(r.left() + 8.0, r.center().y), vec2(16.0, 16.0)),
                    kind,
                    theme::text(),
                );
                ui.painter().text(
                    pos2(r.left() + 24.0, r.center().y),
                    Align2::LEFT_CENTER,
                    t_dyn(kind.name()),
                    theme::semibold(12.5),
                    theme::text(),
                );
                for p in presets.iter().filter(|p| p.settings.kind == kind) {
                    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
                    let shown = if p.builtin {
                        t_dyn(&p.name).to_string()
                    } else {
                        tf!("{name}(사용자)", name = p.name)
                    };
                    let name = format!("{}: {}", t_dyn(kind.name()), shown);
                    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, any, &name));
                    if response.hovered() {
                        ui.painter().rect_filled(r, 2.0, theme::hover());
                    }
                    ui.painter().text(
                        pos2(r.left() + 24.0, r.center().y),
                        Align2::LEFT_CENTER,
                        shown,
                        theme::ui(12.0),
                        if any { theme::text() } else { theme::text_dim() },
                    );
                    if response.clicked() && any {
                        todo.push(Do::Preset(Box::new(p.settings.clone())));
                    }
                }
            }
        });
}

// ------------------------------------------------------------------------------------- 편집

fn edit(
    app: &KatarinaApp,
    ui: &mut Ui,
    rect: Rect,
    clips: &[katarina_core::Clip],
    presets: &[SoundPreset],
    todo: &mut Vec<Do>,
) {
    if clips.is_empty() {
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            t!("여기서 편집할 오디오 클립을 선택하세요"),
            theme::ui(12.0),
            theme::text_faint(),
        );
        return;
    }
    let mut kinds: Vec<Option<AudioType>> = Vec::new();
    for c in clips {
        let k = c.essential.as_ref().map(|e| e.kind);
        if !kinds.contains(&k) {
            kinds.push(k);
        }
    }
    let typed = clips.iter().find_map(|c| c.essential.clone());
    let title = if clips.len() > 1 {
        t!("여러 클립 선택됨").to_string()
    } else {
        clips[0].label(app.project.asset(clips[0].asset))
    };
    let body = Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - FOOTER_H));
    let inner = Rect::from_min_max(body.min + vec2(PAD, 2.0), body.max - vec2(PAD - 2.0, 2.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).id_salt("sound-edit"));
    child.set_clip_rect(inner.intersect(ui.clip_rect()));
    egui::ScrollArea::vertical()
        .id_salt("sound-edit-scroll")
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            ui.set_max_width(ui.available_width() - 10.0);
            ui.label(
                egui::RichText::new(&title)
                    .font(theme::semibold(14.0))
                    .color(theme::text()),
            );
            ui.add_space(6.0);
            match (kinds.as_slice(), &typed) {
                ([Some(_)], Some(st)) => typed_body(app, ui, st, clips.len(), presets, todo),
                _ => {
                    let text = if kinds.len() > 1 {
                        t!("선택한 클립의 오디오 유형이 다릅니다. 함께 편집하려면 한 유형을 지정하세요.")
                    } else {
                        t!("선택 항목에 오디오 유형 지정:")
                    };
                    ui.label(egui::RichText::new(text).color(theme::text_dim()).size(12.0));
                    ui.add_space(6.0);
                    for kind in AudioType::ALL {
                        let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
                        response
                            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, t_dyn(kind.name())));
                        let p = ui.painter();
                        let b = r.shrink(2.0);
                        p.rect_filled(
                            b,
                            4.0,
                            if response.hovered() {
                                theme::hover()
                            } else {
                                theme::field_bg()
                            },
                        );
                        p.rect_stroke(b, 4.0, Stroke::new(1.0, theme::field_border()), StrokeKind::Inside);
                        type_icon(
                            p,
                            Rect::from_center_size(pos2(r.left() + 26.0, r.center().y), vec2(22.0, 22.0)),
                            kind,
                            theme::text(),
                        );
                        p.text(
                            pos2(r.left() + 50.0, r.center().y),
                            Align2::LEFT_CENTER,
                            t_dyn(kind.name()),
                            theme::semibold(13.0),
                            theme::text(),
                        );
                        if response.clicked() {
                            todo.push(Do::Type(kind));
                        }
                    }
                }
            }
            ui.add_space(24.0);
        });
    let st = match kinds.as_slice() {
        [Some(_)] => typed.as_ref(),
        _ => None,
    };
    footer(
        ui,
        Rect::from_min_max(pos2(rect.left(), rect.bottom() - FOOTER_H), rect.max),
        st,
        todo,
    );
}

fn typed_body(
    app: &KatarinaApp,
    ui: &mut Ui,
    st: &EssentialSound,
    count: usize,
    presets: &[SoundPreset],
    todo: &mut Vec<Do>,
) {
    let kind = st.kind;
    // 유형과 "오디오 유형 지우기".
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    type_icon(
        ui.painter(),
        Rect::from_center_size(pos2(r.left() + 10.0, r.center().y), vec2(18.0, 18.0)),
        kind,
        theme::text(),
    );
    ui.painter().text(
        pos2(r.left() + 28.0, r.center().y),
        Align2::LEFT_CENTER,
        t_dyn(kind.name()),
        theme::ui(12.5),
        theme::text(),
    );
    let br = Rect::from_min_max(
        pos2(r.right() - 122.0, r.top() + 3.0),
        pos2(r.right(), r.bottom() - 3.0),
    );
    if button(ui, br, t!("오디오 유형 지우기"), true).clicked() {
        todo.push(Do::Clear);
    }
    ui.add_space(6.0);

    // 사전 설정: [v] 저장 지우기.
    ui.label(
        egui::RichText::new(t!("사전 설정:"))
            .color(theme::text_dim())
            .size(12.0),
    );
    let mine: Vec<&SoundPreset> = presets.iter().filter(|p| p.settings.kind == kind).collect();
    let current = if st.preset.is_empty() {
        t!("(사용자 정의)").to_string()
    } else {
        t_dyn(&st.preset).to_string()
    };
    let deletable = mine.iter().any(|p| !p.builtin && p.name == st.preset);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    let dr = Rect::from_min_max(row.min, pos2(row.right() - 56.0, row.bottom()));
    let response = dropdown(ui, dr, &current, t!("사전 설정"), true);
    egui::Popup::menu(&response).show(|ui| {
        theme::menu_style(ui.style_mut());
        for p in &mine {
            let shown = if p.builtin {
                t_dyn(&p.name).to_string()
            } else {
                tf!("{name}(사용자)", name = p.name)
            };
            if ui.selectable_label(p.name == st.preset, shown).clicked() {
                todo.push(Do::Preset(Box::new(p.settings.clone())));
            }
        }
    });
    let sr = Rect::from_min_size(pos2(row.right() - 50.0, row.top()), vec2(22.0, 22.0));
    let save = ui.interact(sr, egui::Id::unique("sound-preset-save"), Sense::click());
    save.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, t!("사전 설정 저장")));
    save_icon(
        ui.painter(),
        sr.shrink(3.0),
        if save.hovered() {
            theme::text()
        } else {
            theme::text_dim()
        },
    );
    if save.clicked() {
        todo.push(Do::Draft(Some(String::new())));
    }
    let tr = Rect::from_min_size(pos2(row.right() - 24.0, row.top()), vec2(22.0, 22.0));
    let trash = ui.interact(tr, egui::Id::unique("sound-preset-delete"), Sense::click());
    trash.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, deletable, t!("사전 설정 삭제")));
    trash_icon(
        ui.painter(),
        tr.shrink(4.0),
        if deletable {
            theme::text_dim()
        } else {
            theme::text_faint()
        },
    );
    if trash.clicked() && deletable {
        todo.push(Do::DeletePreset(kind, st.preset.clone()));
    }
    // 저장할 이름: Enter로 저장, Esc로 닫는다.
    let focused = egui::Id::unique("sound-preset-draft-focused");
    if let Some(mut draft) = app.sound.draft.clone() {
        ui.add_space(4.0);
        let mut done = None;
        ui.horizontal(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut draft)
                    .hint_text(t!("사전 설정 이름"))
                    .desired_width(ui.available_width() - 60.0),
            );
            field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("사전 설정 이름")));
            // 열린 첫 프레임에 바로 쓸 수 있게 한다.
            if !ui.data(|d| d.get_temp::<bool>(focused).unwrap_or(false)) {
                field.request_focus();
                ui.data_mut(|d| d.insert_temp(focused, true));
            }
            let ok = ui.button(t!("저장"));
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ok.clicked() || entered) && !draft.trim().is_empty() {
                done = Some(Some(draft.trim().to_string()));
            } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                done = Some(None);
            }
        });
        if done.is_some() {
            ui.data_mut(|d| d.remove::<bool>(focused));
        }
        match done {
            Some(Some(name)) => {
                todo.push(Do::SavePreset(name));
                todo.push(Do::Draft(None));
            }
            Some(None) => todo.push(Do::Draft(None)),
            None => todo.push(Do::Draft(Some(draft))),
        }
    }
    ui.add_space(10.0);

    for section in kind.sections() {
        let on = st.section_on(*section);
        let open = app.sound.is_open(*section);
        section_header(ui, *section, open, on, todo);
        if !open {
            continue;
        }
        ui.add_space(4.0);
        let active = on.unwrap_or(true);
        match section {
            Section::Loudness => loudness(app, ui, st, count, todo),
            Section::Repair => {
                slot(ui, st, SlotId::Noise, active, todo);
                slot(ui, st, SlotId::Rumble, active, todo);
                slot(ui, st, SlotId::DeHum, active, todo);
                let hum = usize::from(st.repair.hum_hz == 60);
                if let Some(i) = segmented(ui, "sound-hum", &["50 Hz", "60 Hz"], hum, active && st.repair.dehum.on) {
                    todo.push(Do::Set(Setting::HumHz(if i == 1 { 60 } else { 50 }), None));
                }
                slot(ui, st, SlotId::DeEss, active, todo);
                // 잔향 감소는 효과가 없어 줄이 없다.
            }
            Section::Clarity => {
                slot(ui, st, SlotId::Dynamics, active, todo);
                switch_row(ui, SlotId::Eq.name(), st.clarity.eq.on, active, |on| {
                    todo.push(Do::Set(Setting::SlotOn(SlotId::Eq, on), None))
                });
                let eq_on = active && st.clarity.eq.on;
                let names: Vec<&str> = EQ_PRESETS.iter().map(|p| p.name).collect();
                if let Some(name) = choice(ui, t!("EQ 사전 설정"), &names, &st.clarity.eq_preset, eq_on) {
                    todo.push(Do::Set(Setting::EqPreset(name), None));
                }
                amount_slider(
                    ui,
                    t!("수량"),
                    t!("EQ 수량"),
                    SlotId::Eq,
                    st.clarity.eq.amount,
                    eq_on,
                    todo,
                );
                switch_row(ui, SlotId::Enhance.name(), st.clarity.enhance.on, active, |on| {
                    todo.push(Do::Set(Setting::SlotOn(SlotId::Enhance, on), None))
                });
                let enhance_on = active && st.clarity.enhance.on;
                if let Some(i) = segmented(
                    ui,
                    "sound-tone",
                    &[t!("저음"), t!("고음")],
                    st.clarity.enhance_tone as usize,
                    enhance_on,
                ) {
                    todo.push(Do::Set(Setting::EnhanceTone(i as u32), None));
                }
                amount_slider(
                    ui,
                    t!("믹스"),
                    t!("음성 향상 믹스"),
                    SlotId::Enhance,
                    st.clarity.enhance.amount,
                    enhance_on,
                    todo,
                );
            }
            Section::Creative => {
                switch_row(ui, SlotId::Reverb.name(), st.creative.reverb.on, active, |on| {
                    todo.push(Do::Set(Setting::SlotOn(SlotId::Reverb, on), None))
                });
                ui.label(
                    egui::RichText::new(t!("사전 설정:"))
                        .color(theme::text_dim())
                        .size(12.0),
                );
                let reverb_on = active && st.creative.reverb.on;
                let names: Vec<&str> = REVERB_PRESETS.iter().map(|p| p.name).collect();
                if let Some(name) = choice(ui, t!("잔향 사전 설정"), &names, &st.creative.reverb_preset, reverb_on)
                {
                    todo.push(Do::Set(Setting::ReverbPreset(name), None));
                }
                amount_slider(
                    ui,
                    t!("수량"),
                    t!("잔향 수량"),
                    SlotId::Reverb,
                    st.creative.reverb.amount,
                    reverb_on,
                    todo,
                );
                if kind == AudioType::Ambience {
                    slot(ui, st, SlotId::Width, active, todo);
                }
            }
            Section::Ducking => ducking(app, ui, st, active, todo),
            Section::Duration => {
                ui.label(
                    egui::RichText::new(
                        t!("음악을 목표 길이로 리믹스하는 기능은 아직 없습니다. 대신 클립을 트림하고 크로스페이드를 추가하세요."),
                    )
                    .color(theme::text_faint())
                    .size(11.5),
                );
            }
            Section::Pan => {
                let v = f64::from(st.pan.value) / 10.0;
                if let Some((nv, first)) = slider(
                    ui,
                    Some(t!("팬")),
                    t!("팬"),
                    &format!("{v:.1}"),
                    v,
                    (-100.0, 100.0),
                    active,
                ) {
                    todo.push(Do::Set(Setting::Pan((nv * 10.0).round() as i32), Some(first)));
                }
            }
        }
        ui.add_space(8.0);
    }
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .line_segment([r.left_top(), r.right_top()], Stroke::new(1.0, theme::separator()));
}

fn loudness(app: &KatarinaApp, ui: &mut Ui, st: &EssentialSound, count: usize, todo: &mut Vec<Do>) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    let br = Rect::from_min_size(r.min + vec2(0.0, 2.0), vec2(104.0, 24.0));
    // 분석은 한 번에 하나다.
    let busy = app.sound.job.is_some();
    if button(ui, br, t!("자동 일치"), !busy).clicked() && !busy {
        todo.push(Do::Match);
    }
    let measuring = app.sound.job.as_ref().is_some_and(|j| j.matching);
    let text = match (measuring, st.loudness.measured, st.loudness.target) {
        (true, ..) => t!("재는 중…").to_string(),
        (false, Some(m), Some(t)) => format!(
            "{:.1} → {:.1} LUFS ({:+.1} dB)",
            f64::from(m) / 10.0,
            f64::from(t) / 10.0,
            f64::from(st.loudness.gain) / 10.0
        ),
        _ => t!("아직 일치 안 됨").to_string(),
    };
    ui.painter().text(
        pos2(br.right() + 10.0, r.center().y),
        Align2::LEFT_CENTER,
        text,
        theme::ui(11.5),
        theme::text_dim(),
    );
    if count > 1 {
        ui.label(
            egui::RichText::new(tf!("클립 {count}개를 각각 개별 일치시킵니다.", count))
                .color(theme::text_faint())
                .size(11.0),
        );
    }
}

fn ducking(app: &KatarinaApp, ui: &mut Ui, st: &EssentialSound, active: bool, todo: &mut Vec<Do>) {
    let d = &st.ducking;
    ui.label(
        egui::RichText::new(t!("더킹 기준:"))
            .color(theme::text_dim())
            .size(12.0),
    );
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    let mut x = r.left();
    for kind in AudioType::ALL {
        let br = Rect::from_min_size(pos2(x, r.top() + 2.0), vec2(30.0, 26.0));
        let on = d.against.contains(&kind);
        let response = toggle(ui, br, on, active, &tf!("더킹 기준: {kind}", kind = t_dyn(kind.name())));
        type_icon(
            ui.painter(),
            br.shrink(6.0),
            kind,
            if on { theme::text() } else { theme::text_faint() },
        );
        if response.clicked() && active {
            let mut against = d.against.clone();
            if on {
                against.retain(|k| *k != kind);
            } else {
                against.push(kind);
            }
            todo.push(Do::Set(Setting::DuckAgainst(against), None));
        }
        x += 34.0;
    }
    let br = Rect::from_min_size(pos2(x + 4.0, r.top() + 2.0), vec2(84.0, 26.0));
    let on = d.against_untyped;
    let response = toggle(ui, br, on, active, t!("더킹 기준: 태그 없음"));
    ui.painter().text(
        br.center(),
        Align2::CENTER_CENTER,
        t!("태그 없음"),
        theme::ui(11.5),
        if on { theme::text() } else { theme::text_faint() },
    );
    if response.clicked() && active {
        todo.push(Do::Set(Setting::DuckUntagged(!on), None));
    }
    let v = f64::from(d.sensitivity) / 10.0;
    if let Some((nv, first)) = slider(
        ui,
        Some(t!("감도")),
        t!("감도"),
        &format!("{v:.1}"),
        v,
        (0.0, 10.0),
        active,
    ) {
        todo.push(Do::Set(Setting::Sensitivity((nv * 10.0).round() as i32), Some(first)));
    }
    let v = f64::from(d.reduce) / 10.0;
    if let Some((nv, first)) = slider(
        ui,
        Some(t!("감소량")),
        t!("감소량"),
        &format!("{v:.1} dB"),
        v,
        (-40.0, 0.0),
        active,
    ) {
        todo.push(Do::Set(Setting::Reduce((nv * 10.0).round() as i32), Some(first)));
    }
    // 페이드는 ms로 끌고 10 ms 단위로 둔다.
    let v = f64::from(d.fade);
    if let Some((nv, first)) = slider(
        ui,
        Some(t!("페이드")),
        t!("페이드"),
        &format!("{v:.0} ms"),
        v,
        (0.0, 5000.0),
        active,
    ) {
        todo.push(Do::Set(Setting::Fade(((nv / 10.0).round() * 10.0) as i32), Some(first)));
    }
    ui.add_space(4.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    let br = Rect::from_min_size(r.min + vec2(0.0, 2.0), vec2(150.0, 24.0));
    let busy = app.sound.job.is_some();
    if button(ui, br, t!("키프레임 생성"), active && !busy).clicked() && active && !busy {
        todo.push(Do::Duck);
    }
}

fn footer(ui: &mut Ui, rect: Rect, st: Option<&EssentialSound>, todo: &mut Vec<Do>) {
    ui.painter().line_segment(
        [
            pos2(rect.left() + PAD, rect.top() + 4.0),
            pos2(rect.right() - PAD, rect.top() + 4.0),
        ],
        Stroke::new(1.0, theme::separator()),
    );
    let Some(st) = st else { return };
    // 클립 볼륨: 켜기, 이름, 파란 값, 슬라이더.
    let row = Rect::from_min_max(
        pos2(rect.left() + PAD, rect.top() + 12.0),
        pos2(rect.right() - PAD, rect.top() + 34.0),
    );
    let sw = Rect::from_min_size(row.min + vec2(0.0, 4.0), vec2(28.0, 14.0));
    if switch(ui, sw, st.volume.on, true, t!("클립 볼륨")).clicked() {
        todo.push(Do::Set(Setting::VolumeOn(!st.volume.on), None));
    }
    ui.painter().text(
        pos2(row.left() + 38.0, row.center().y),
        Align2::LEFT_CENTER,
        t!("클립 볼륨"),
        theme::ui(12.5),
        theme::text(),
    );
    let level = f64::from(st.volume.level) / 10.0;
    ui.painter().text(
        pos2(row.right() - 18.0, row.center().y),
        Align2::RIGHT_CENTER,
        format!("{level:.1}"),
        theme::ui(12.0),
        theme::timecode_color(),
    );
    ui.painter().text(
        pos2(row.right(), row.center().y),
        Align2::RIGHT_CENTER,
        "dB",
        theme::ui(12.0),
        theme::text_dim(),
    );
    let track = Rect::from_min_max(
        pos2(row.left() + 38.0, row.bottom() + 6.0),
        pos2(row.right(), row.bottom() + 18.0),
    );
    if let Some((nv, first)) = slider_track(ui, track, t!("클립 볼륨"), level, (-24.0, 15.0), st.volume.on) {
        todo.push(Do::Set(Setting::VolumeLevel((nv * 10.0).round() as i32), Some(first)));
    }
    let mr = Rect::from_min_size(pos2(rect.left() + PAD, rect.bottom() - 24.0), vec2(28.0, 14.0));
    if switch(ui, mr, st.mute, true, t!("음소거")).clicked() {
        todo.push(Do::Set(Setting::Mute(!st.mute), None));
    }
    ui.painter().text(
        pos2(mr.right() + 10.0, mr.center().y),
        Align2::LEFT_CENTER,
        t!("음소거"),
        theme::ui(12.5),
        theme::text(),
    );
}

// ------------------------------------------------------------------------------------- 위젯

/// 구역 머리: 구분선, 펼침 화살촉, 굵은 이름, 오른쪽의 켜기.
fn section_header(ui: &mut Ui, section: Section, open: bool, on: Option<bool>, todo: &mut Vec<Do>) {
    let name = t_dyn(section.name());
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, name));
    ui.painter()
        .line_segment([r.left_top(), r.right_top()], Stroke::new(1.0, theme::separator()));
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(r.left() + 10.0, r.center().y), vec2(11.0, 11.0)),
        if open { Icon::ChevronDown } else { Icon::ChevronRight },
        theme::text(),
    );
    ui.painter().text(
        pos2(r.left() + 30.0, r.center().y),
        Align2::LEFT_CENTER,
        name,
        theme::semibold(13.0),
        theme::text(),
    );
    if let Some(on) = on {
        let sw = Rect::from_center_size(pos2(r.right() - 16.0, r.center().y), vec2(30.0, 15.0));
        if switch(ui, sw, on, true, name).clicked() {
            todo.push(Do::Set(Setting::Section(section, !on), None));
            return;
        }
    }
    if response.clicked() {
        todo.push(Do::Twirl(section, !open));
    }
}

/// 알약 모양 켜기 단추. 켜면 밝게 채우고 손잡이가 오른쪽, 끄면 테두리만이고 손잡이가 왼쪽이다.
fn switch(ui: &mut Ui, r: Rect, on: bool, active: bool, name: &str) -> egui::Response {
    let response = ui.interact(r.expand(3.0), egui::Id::unique(("sound-switch", name)), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, active, on, name));
    let p = ui.painter();
    let rad = r.height() / 2.0;
    let dim = |c: Color32| if active { c } else { c.gamma_multiply(0.5) };
    if on {
        p.rect_filled(r, rad, dim(SWITCH_FILL));
        p.circle_filled(pos2(r.right() - rad, r.center().y), rad - 3.0, SWITCH_KNOB);
    } else {
        let border = if response.hovered() && active {
            theme::control_handle_dim()
        } else {
            SWITCH_BORDER
        };
        p.rect_stroke(r, rad, Stroke::new(1.5, dim(border)), StrokeKind::Inside);
        p.circle_stroke(
            pos2(r.left() + rad, r.center().y),
            rad - 3.0,
            Stroke::new(1.5, dim(SWITCH_FILL)),
        );
    }
    response
}

/// 켜기와 이름 줄(30 높이). 누르면 `changed`에 새 값을 넘긴다.
fn switch_row(ui: &mut Ui, label: &str, on: bool, active: bool, changed: impl FnOnce(bool)) {
    let label = t_dyn(label);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    let sw = Rect::from_min_size(pos2(r.left(), r.center().y - 7.5), vec2(30.0, 15.0));
    if switch(ui, sw, on, active, label).clicked() && active {
        changed(!on);
    }
    ui.painter().text(
        pos2(sw.right() + 12.0, r.center().y),
        Align2::LEFT_CENTER,
        label,
        theme::ui(12.5),
        if active { theme::text() } else { theme::text_faint() },
    );
}

/// 칸 하나: 켜기 줄과 이름 없는 0–10 슬라이더.
fn slot(ui: &mut Ui, st: &EssentialSound, id: SlotId, active: bool, todo: &mut Vec<Do>) {
    let s = st.slot(id);
    switch_row(ui, id.name(), s.on, active, |on| {
        todo.push(Do::Set(Setting::SlotOn(id, on), None))
    });
    let v = f64::from(s.amount) / 10.0;
    let name = tf!("{name} 수량", name = t_dyn(id.name()));
    if let Some((nv, first)) = slider(ui, None, &name, &format!("{v:.1}"), v, (0.0, 10.0), active && s.on) {
        todo.push(Do::Set(Setting::Amount(id, (nv * 10.0).round() as i32), Some(first)));
    }
}

/// 이름이 보이는 0–10 양 슬라이더(EQ·잔향의 수량, 음성 향상의 믹스).
fn amount_slider(ui: &mut Ui, label: &str, name: &str, id: SlotId, amount: i32, active: bool, todo: &mut Vec<Do>) {
    let v = f64::from(amount) / 10.0;
    if let Some((nv, first)) = slider(ui, Some(label), name, &format!("{v:.1}"), v, (0.0, 10.0), active) {
        todo.push(Do::Set(Setting::Amount(id, (nv * 10.0).round() as i32), Some(first)));
    }
}

/// 슬라이더 줄: 이름이 있으면 46 높이(위에 이름과 값, 아래에 줄), 없으면 26 높이(줄은 왼쪽 42부터, 값은 오른쪽).
/// 바뀌면 (새 값, 끌기의 첫 변경인지).
fn slider(
    ui: &mut Ui,
    label: Option<&str>,
    name: &str,
    text: &str,
    v: f64,
    range: (f64, f64),
    active: bool,
) -> Option<(f64, bool)> {
    let h = if label.is_some() { 46.0 } else { 26.0 };
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    let color = if active { theme::text_dim() } else { theme::text_faint() };
    let track = match label {
        Some(label) => {
            ui.painter().text(
                pos2(r.left(), r.top() + 10.0),
                Align2::LEFT_CENTER,
                label,
                theme::ui(12.5),
                if active { theme::text() } else { theme::text_faint() },
            );
            ui.painter().text(
                pos2(r.right(), r.top() + 10.0),
                Align2::RIGHT_CENTER,
                text,
                theme::ui(11.5),
                color,
            );
            Rect::from_min_max(pos2(r.left(), r.top() + 26.0), pos2(r.right(), r.top() + 38.0))
        }
        None => {
            ui.painter().text(
                pos2(r.right(), r.center().y),
                Align2::RIGHT_CENTER,
                text,
                theme::ui(11.5),
                color,
            );
            Rect::from_min_max(
                pos2(r.left() + 42.0, r.center().y - 6.0),
                pos2(r.right() - 40.0, r.center().y + 6.0),
            )
        }
    };
    slider_track(ui, track, name, v, range, active)
}

/// 줄과 속 빈 고리 손잡이. 끌거나 누르면 0.1 단위로 맞춘 값과, 이번이 그 끌기의 첫 변경인지를 돌려준다.
fn slider_track(
    ui: &mut Ui,
    track: Rect,
    name: &str,
    v: f64,
    (lo, hi): (f64, f64),
    active: bool,
) -> Option<(f64, bool)> {
    let y = track.center().y;
    let f = ((v - lo) / (hi - lo)).clamp(0.0, 1.0) as f32;
    let kx = track.left() + f * track.width();
    let id = egui::Id::unique(("sound-slider", name));
    let response = ui.interact(track.expand2(vec2(6.0, 4.0)), id, Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::slider(active, v, name));
    let line = if active { SWITCH_BORDER } else { SLIDER_OFF_TRACK };
    let p = ui.painter();
    if kx - 7.0 > track.left() {
        p.line_segment([pos2(track.left(), y), pos2(kx - 7.0, y)], Stroke::new(1.5, line));
    }
    if kx + 7.0 < track.right() {
        p.line_segment([pos2(kx + 7.0, y), pos2(track.right(), y)], Stroke::new(1.5, line));
    }
    p.circle_filled(pos2(kx, y), 6.0, theme::panel_bg());
    let ring = if response.dragged() && active {
        theme::timecode_color()
    } else if active {
        SWITCH_FILL
    } else {
        SLIDER_OFF_KNOB
    };
    p.circle_stroke(pos2(kx, y), 6.0, Stroke::new(1.6, ring));
    if !active {
        return None;
    }
    // 끌기의 첫 변경은 새 단계, 그 뒤는 합친다.
    let sent = id.with("sent");
    if response.drag_started() || response.clicked() {
        ui.data_mut(|d| d.insert_temp(sent, false));
    }
    if !(response.dragged() || response.clicked()) {
        return None;
    }
    let pointer = response.interact_pointer_pos()?;
    let nf = f64::from((pointer.x - track.left()) / track.width()).clamp(0.0, 1.0);
    let nv = ((lo + nf * (hi - lo)) * 10.0).round() / 10.0;
    if (nv - v).abs() < 1e-9 {
        return None;
    }
    let first = !ui.data(|d| d.get_temp::<bool>(sent).unwrap_or(false));
    ui.data_mut(|d| d.insert_temp(sent, true));
    Some((nv, first || response.clicked()))
}

/// 나란한 선택 단추(50 Hz | 60 Hz, 저음 | 고음): 84×22, 왼쪽 42부터 4 간격. 고른 번호가 바뀌면 그 번호.
fn segmented(ui: &mut Ui, salt: &str, options: &[&str], selected: usize, active: bool) -> Option<usize> {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    let mut picked = None;
    for (i, option) in options.iter().enumerate() {
        let br = Rect::from_min_size(pos2(r.left() + 42.0 + i as f32 * 88.0, r.top() + 3.0), vec2(84.0, 22.0));
        let response = ui.interact(br, egui::Id::unique((salt, i)), Sense::click());
        let on = i == selected;
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, active, on, *option));
        let fill = if on {
            theme::pressed()
        } else if response.hovered() && active {
            theme::hover()
        } else {
            theme::field_bg()
        };
        ui.painter().rect_filled(br, 4.0, fill);
        ui.painter().text(
            br.center(),
            Align2::CENTER_CENTER,
            *option,
            theme::ui(11.5),
            if active { theme::text() } else { theme::text_faint() },
        );
        if response.clicked() && active && !on {
            picked = Some(i);
        }
    }
    picked
}

/// 켜고 끄는 작은 단추(더킹 기준): 켜면 눌린 바탕.
fn toggle(ui: &mut Ui, r: Rect, on: bool, active: bool, name: &str) -> egui::Response {
    let response = ui.interact(r, egui::Id::unique(("sound-toggle", name)), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, active, on, name));
    let fill = if on {
        theme::pressed()
    } else if response.hovered() && active {
        theme::hover()
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(r, 4.0, fill);
    response
}

/// 단추: 입력란 바탕(올리면 밝게), 1 테두리, 둥글기 4, 글 12.
fn button(ui: &mut Ui, r: Rect, text: &str, enabled: bool) -> egui::Response {
    let response = ui.interact(r, egui::Id::unique(("sound-button", text)), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, text));
    let p = ui.painter();
    p.rect_filled(
        r,
        4.0,
        if response.hovered() && enabled {
            BUTTON_HOVER
        } else {
            theme::field_bg()
        },
    );
    p.rect_stroke(r, 4.0, Stroke::new(1.0, BUTTON_BORDER), StrokeKind::Inside);
    p.text(
        r.center(),
        Align2::CENTER_CENTER,
        text,
        theme::ui(12.0),
        if enabled { theme::text() } else { theme::text_faint() },
    );
    response
}

/// 펼침 상자(둥근 4, 입력란 바탕, 글 12, 오른쪽 화살촉). 누르면 [`egui::Popup::menu`]로 목록을 연다.
fn dropdown(ui: &mut Ui, rect: Rect, text: &str, name: &str, active: bool) -> egui::Response {
    let sense = if active { Sense::click() } else { Sense::hover() };
    let response = ui.interact(rect, egui::Id::unique(("sound-dropdown", name)), sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, active, name));
    let p = ui.painter();
    p.rect_filled(rect, 4.0, theme::field_bg());
    let border = if response.hovered() && active {
        theme::pressed()
    } else {
        theme::field_border()
    };
    p.rect_stroke(rect, 4.0, Stroke::new(1.0, border), StrokeKind::Inside);
    let color = if active { theme::text() } else { theme::text_faint() };
    p.with_clip_rect(rect.shrink(1.0)).text(
        pos2(rect.left() + 9.0, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        theme::ui(12.0),
        color,
    );
    icons::paint(
        p,
        Rect::from_center_size(pos2(rect.right() - 11.0, rect.center().y), vec2(9.0, 9.0)),
        Icon::ChevronDown,
        theme::text_dim(),
    );
    response
}

/// 이름 목록의 펼침 상자 줄(EQ·잔향 사전 설정). 고른 이름이 바뀌면 그 이름.
fn choice(ui: &mut Ui, name: &str, names: &[&str], current: &str, active: bool) -> Option<String> {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let response = dropdown(ui, r.shrink2(vec2(2.0, 2.0)), t_dyn(current), name, active);
    let mut picked = None;
    egui::Popup::menu(&response).show(|ui| {
        theme::menu_style(ui.style_mut());
        for n in names {
            if ui.selectable_label(*n == current, t_dyn(n)).clicked() && *n != current {
                picked = Some(n.to_string());
            }
        }
    });
    picked
}

// ------------------------------------------------------------------------------------- 그림

/// 오디오 유형의 그림(코드로 그린다): 말풍선, 8분음표, 열두 갈래 빛살, 물결 셋.
fn type_icon(p: &Painter, r: Rect, kind: AudioType, color: Color32) {
    let s = Stroke::new(1.4, color);
    let at = |x: f32, y: f32| pos2(r.left() + x * r.width(), r.top() + y * r.height());
    match kind {
        AudioType::Dialogue => {
            let b = Rect::from_min_max(at(0.08, 0.12), at(0.92, 0.68));
            p.rect_stroke(b, r.width() * 0.16, s, StrokeKind::Middle);
            p.add(egui::Shape::line(vec![at(0.3, 0.68), at(0.24, 0.9), at(0.48, 0.68)], s));
        }
        AudioType::Music => {
            p.circle_filled(at(0.32, 0.78), r.width() * 0.15, color);
            p.line_segment([at(0.45, 0.78), at(0.45, 0.1)], s);
            p.add(egui::Shape::line(vec![at(0.45, 0.1), at(0.78, 0.3), at(0.78, 0.48)], s));
        }
        AudioType::Sfx => {
            let c = r.center();
            for k in 0..12 {
                let a = k as f32 * std::f32::consts::TAU / 12.0;
                let len = if k % 2 == 0 { 0.5 } else { 0.3 } * r.width();
                p.line_segment([c, c + vec2(a.cos(), a.sin()) * len], s);
            }
        }
        AudioType::Ambience => {
            for (k, y) in [0.3f32, 0.55, 0.8].iter().enumerate() {
                let points: Vec<_> = (0..=12)
                    .map(|i| {
                        let x = i as f32 / 12.0;
                        at(0.05 + x * 0.9, *y + 0.07 * (x * std::f32::consts::TAU + k as f32).sin())
                    })
                    .collect();
                p.add(egui::Shape::line(points, s));
            }
        }
    }
}

/// 사전 설정 저장: 받침으로 내려가는 화살표.
fn save_icon(p: &Painter, r: Rect, color: Color32) {
    let s = Stroke::new(1.4, color);
    let at = |x: f32, y: f32| pos2(r.left() + x * r.width(), r.top() + y * r.height());
    p.line_segment([at(0.5, 0.05), at(0.5, 0.62)], s);
    p.add(egui::Shape::line(
        vec![at(0.28, 0.42), at(0.5, 0.64), at(0.72, 0.42)],
        s,
    ));
    p.add(egui::Shape::line(
        vec![at(0.08, 0.6), at(0.08, 0.92), at(0.92, 0.92), at(0.92, 0.6)],
        s,
    ));
}

/// 사전 설정 삭제: 휴지통.
fn trash_icon(p: &Painter, r: Rect, color: Color32) {
    let s = Stroke::new(1.4, color);
    let at = |x: f32, y: f32| pos2(r.left() + x * r.width(), r.top() + y * r.height());
    p.line_segment([at(0.1, 0.2), at(0.9, 0.2)], s);
    p.add(egui::Shape::line(
        vec![at(0.38, 0.2), at(0.38, 0.06), at(0.62, 0.06), at(0.62, 0.2)],
        s,
    ));
    p.add(egui::Shape::line(
        vec![at(0.2, 0.2), at(0.26, 0.95), at(0.74, 0.95), at(0.8, 0.2)],
        s,
    ));
    p.line_segment([at(0.42, 0.38), at(0.42, 0.8)], s);
    p.line_segment([at(0.58, 0.38), at(0.58, 0.8)], s);
}

#[cfg(test)]
mod tests {
    use super::*;
    use katarina_core::essential::DEFAULT_PRESET;

    #[test]
    fn an_unreadable_sound_preset_file_is_kept_before_it_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(PRESETS_FILE);
        fs::write(&file, br#"{"format":"something else","version":1,"presets":[]}"#).unwrap();
        let mut presets = UserPresets::load(Some(file.clone()));
        presets
            .save("내 목소리", &EssentialSound::new(AudioType::Dialogue))
            .unwrap();
        let kept = dir.path().join(format!("{PRESETS_FILE}.bak"));
        assert!(fs::read_to_string(kept).unwrap().contains("something else"));
        assert_eq!(UserPresets::load(Some(file)).list.len(), 1);
    }

    #[test]
    fn user_presets_refuse_builtin_names_replace_same_names_and_persist() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("설정").join(PRESETS_FILE);
        let mut presets = UserPresets::load(Some(file.clone()));
        let mut st = EssentialSound::new(AudioType::Dialogue);
        st.set(&Setting::SlotOn(SlotId::Noise, true)).unwrap();
        st.loudness.gain = -40;
        st.volume.on = true;
        st.mute = true;
        assert!(presets.save("  ", &st).is_err());
        assert!(presets.save("팟캐스트 음성", &st).is_err(), "built-in name");
        assert!(presets.save(DEFAULT_PRESET, &st).is_err());
        assert_eq!(presets.save(" 내 목소리 ", &st).unwrap(), "내 목소리");
        // 같은 이름은 바꾼다(대소문자 무시).
        st.set(&Setting::SlotOn(SlotId::Rumble, true)).unwrap();
        presets.save("내 목소리", &st).unwrap();
        let mine: Vec<SoundPreset> = presets.all().into_iter().filter(|p| !p.builtin).collect();
        assert_eq!(mine.len(), 1);
        let saved = &mine[0].settings;
        assert!(saved.repair.rumble.on);
        assert_eq!(saved.preset, "내 목소리");
        assert_eq!((saved.loudness.gain, saved.volume.on, saved.mute), (0, false, false));
        // 파일에서 다시 읽힌다.
        let back = UserPresets::load(Some(file.clone()));
        assert_eq!(back.list, presets.list);
        // 지우기는 사용자 사전 설정만.
        assert!(!presets.remove(AudioType::Dialogue, "팟캐스트 음성").unwrap());
        assert!(presets.remove(AudioType::Dialogue, "내 목소리").unwrap());
        assert!(UserPresets::load(Some(file)).list.is_empty());
        // 파일이 없으면 남기지 않는다.
        let mut memory = UserPresets::load(None);
        memory.save("기억만", &st).unwrap();
        assert_eq!(memory.all().iter().filter(|p| !p.builtin).count(), 1);
    }
}
