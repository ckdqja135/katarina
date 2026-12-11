//! 설정 창(FilmCraft `crates/ui-egui/src/panels/settings.rs`의 "Preferences" 창과 같은 배치). macOS는
//! Katarina ▸ 설정, 그 밖에서는 편집 ▸ 설정에서 연다(⌘,는 일반 쪽). 위에 제목 줄, 왼쪽에 쪽 목록, 오른쪽에 그 쪽의
//! 항목([`pages`]), 아래에 재설정… · 취소 · 확인이 있다. 고친 값은 설정 파일과 같은 모양의 사본에 두었다가 확인을
//! 누르면 설정 파일에 남기고 바로 적용한다([`KatarinaApp::apply_settings`]). 취소와 Esc는 버린다.
//!
//! 설정이 하는 일은 그 기능이 있는 곳에서 읽는다: 모양과 도구 설명은 [`KatarinaApp::follow_appearance`], 기본 길이와
//! 레이블 기본값은 [`katarina_core::defaults`], 레이블 색과 이름은 [`theme::label_rgb`], 오디오 장치는
//! [`katarina_media::set_output_config`], 미디어 캐시는 [`crate::media_cache`]. 그 밖은 각 명령이
//! `self.prefs.settings`를 읽는다.

mod pages;

use std::path::{Path, PathBuf};

use eframe::egui::{self, Align, Align2, Color32, CornerRadius, Layout, Rect, RichText, Sense, Stroke, Ui, vec2};
use katarina_core::Label;
use katarina_i18n::{Language, t, t_dyn, tf};
use katarina_media::{AudioDevices, OutputConfig};
use serde_json::{Value, json};

use super::KatarinaApp;
use super::recovery::{modal_frame, pill};
use crate::menu::PrefsPage;
use crate::prefs::{self, Prefs};
use crate::theme::{self, Palette};
use pages::{Custom, Devices, Field, Kind, Row};

/// 창 너비, 쪽 목록 너비와 줄 높이, 항목 이름 칸 너비(FilmCraft와 같다).
const W: f32 = 900.0;
const BODY_H: f32 = 600.0;
const LIST_W: f32 = 216.0;
const ROW_H: f32 = 24.6;
const LABEL_W: f32 = 250.0;

/// 열려 있는 설정 창: 보는 쪽과 고치는 중인 값.
pub(super) struct PrefsDraft {
    page: PrefsPage,
    /// 설정 파일과 같은 모양의 값([`pages`]의 열쇠로 읽고 쓴다).
    values: Value,
    /// 오디오 하드웨어 쪽의 장치 목록과 그것을 읽은 (장치 클래스, 기본 출력).
    devices: Option<((String, String), AudioDevices)>,
    /// 미디어 캐시 쪽에 보이는 (위치, 파일 수, 크기). 위치가 `None`이면 이 실행에서는 미디어 캐시가 없다.
    cache: Option<(Option<PathBuf>, usize, u64)>,
    /// 쪽 아래에 보이는 알림(삭제… 결과).
    message: String,
}

/// 지금 보이는 모양(바뀌면 egui 스타일을 다시 만든다).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Look {
    theme: String,
    highlight: Option<[u8; 3]>,
    contrast: bool,
    animations: bool,
    tool_tips: bool,
}

/// 쪽을 그리면서 앱에 부탁하는 일(창을 그린 뒤 한다).
#[derive(Default)]
struct Asks {
    /// 찾아보기…: 고른 폴더를 넣을 열쇠.
    browse: Option<&'static str>,
    /// 미디어 캐시 ▸ 삭제….
    clean: bool,
}

/// 쪽을 그리는 데 쓰는 앱의 상태.
struct Shown<'a> {
    auto_save_status: &'a [String],
    system_light: Option<bool>,
}

/// 아래 단추.
enum Done {
    Ok,
    Cancel,
}

impl KatarinaApp {
    pub(super) fn open_preferences(&mut self, page: PrefsPage) {
        self.preferences = Some(PrefsDraft {
            page,
            values: serde_json::to_value(&self.prefs).expect("prefs serialize"),
            devices: None,
            cache: None,
            message: String::new(),
        });
    }

    pub(super) fn preferences_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.preferences.take() else {
            return;
        };
        self.fill_draft(&mut draft);
        let status = if draft.page == PrefsPage::AutoSave {
            self.auto_save_status()
        } else {
            Vec::new()
        };
        let shown = Shown {
            auto_save_status: &status,
            system_light: ctx.system_theme().map(|t| t == egui::Theme::Light),
        };
        let mut asks = Asks::default();
        // 작은 창에서도 아래 단추가 보이게 쪽 높이를 줄인다.
        let body_h = (ctx.content_rect().height() - 140.0).clamp(240.0, BODY_H);
        let mut done = None;
        let modal = egui::Modal::new(egui::Id::unique("preferences-modal"))
            .frame(modal_frame())
            .show(ctx, |ui| {
                ui.set_width(W);
                // 프리미어처럼 창 이름은 "설정".
                title_bar(ui, W, t!("설정"));
                ui.add_space(14.0);
                ui.horizontal_top(|ui| {
                    ui.add_space(20.0);
                    if page_list(ui, &mut draft.page, body_h) {
                        draft.message.clear();
                    }
                    ui.add_space(20.0);
                    ui.vertical(|ui| {
                        ui.set_width(W - LIST_W - 60.0);
                        ui.set_height(body_h);
                        egui::ScrollArea::vertical()
                            .id_salt(("preferences-page", draft.page))
                            .auto_shrink([false, false])
                            .max_height(body_h)
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 6.0;
                                let page = pages::rows(draft.page);
                                rows(ui, &mut draft, page, &shown, &mut asks);
                                if !draft.message.is_empty() {
                                    ui.add_space(6.0);
                                    note(ui, &draft.message);
                                }
                            });
                    });
                });
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    // 이 쪽을 기본값으로(확인을 눌러야 남는다).
                    if pill(ui, t!("재설정…"), false) {
                        let defaults = serde_json::to_value(Prefs::default()).expect("prefs serialize");
                        for key in pages::reset_keys(draft.page) {
                            put(&mut draft.values, key, get(&defaults, key).clone());
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(20.0);
                        if pill(ui, t!("확인"), true) {
                            done = Some(Done::Ok);
                        }
                        if pill(ui, t!("취소"), false) {
                            done = Some(Done::Cancel);
                        }
                    });
                });
                ui.add_space(14.0);
            });
        if let Some(key) = asks.browse {
            let start = PathBuf::from(get(&draft.values, key).as_str().unwrap_or_default());
            if let Some(dir) = (self.services.pick_export_folder)(&start) {
                put(&mut draft.values, key, json!(dir));
            }
        }
        if asks.clean {
            let (files, bytes) = self.clean_media_cache();
            draft.message = tf!(
                "파일 {files}개 삭제됨, {size}.",
                files,
                size = crate::media_cache::size_text(bytes)
            );
            draft.cache = None;
        }
        // 창 밖을 누르거나 Esc를 누르면 닫는다(끄는 중이 아니면).
        if done.is_none() && modal.should_close() && !ctx.input(|i| i.pointer.any_down()) {
            done = Some(Done::Cancel);
        }
        match done {
            Some(Done::Ok) => self.apply_preferences(draft, ctx),
            Some(Done::Cancel) => {}
            None => self.preferences = Some(draft),
        }
    }

    /// 쪽이 보여 줄 것을 읽어 둔다: 오디오 장치 목록(장치를 쓰는 실행에서만)과 미디어 캐시의 크기.
    fn fill_draft(&self, draft: &mut PrefsDraft) {
        if draft.page == PrefsPage::AudioHardware {
            let host = get(&draft.values, "audio_hardware.device_class")
                .as_str()
                .unwrap_or_default();
            let output = get(&draft.values, "audio_hardware.default_output")
                .as_str()
                .unwrap_or_default();
            let key = (host.to_string(), output.to_string());
            if draft.devices.as_ref().is_none_or(|(k, _)| *k != key) {
                let devices = match self.services.audio {
                    katarina_media::AudioBackend::Device => katarina_media::audio_devices(host, output),
                    _ => AudioDevices::default(),
                };
                draft.devices = Some((key, devices));
            }
        }
        if draft.page == PrefsPage::MediaCache && draft.cache.is_none() {
            let dir = self.media_cache_dir();
            let (files, bytes) = dir.as_deref().map_or((0, 0), crate::media_cache::usage);
            draft.cache = Some((dir, files, bytes));
        }
    }

    /// 확인: 설정 파일에 남기고 적용한다.
    fn apply_preferences(&mut self, draft: PrefsDraft, ctx: &egui::Context) {
        let next: Prefs = match serde_json::from_value(draft.values) {
            Ok(next) => next,
            Err(error) => {
                log::warn!("preferences draft did not parse: {error}");
                return;
            }
        };
        let mut auto_save = next.auto_save;
        auto_save.clamp();
        let mut settings = next.settings;
        settings.clamp();
        let old = &self.prefs;
        if auto_save == old.auto_save
            && settings == old.settings
            && next.proxies == old.proxies
            && next.selection_follows_playhead == old.selection_follows_playhead
        {
            return;
        }
        let auto_save_changed = auto_save != old.auto_save;
        let proxies_changed = next.proxies != old.proxies;
        let audio_changed = settings.audio_hardware != old.settings.audio_hardware;
        let cache_changed = settings.media_cache != old.settings.media_cache;
        self.prefs.auto_save = auto_save;
        self.prefs.settings = settings;
        self.prefs.proxies = next.proxies;
        self.prefs.selection_follows_playhead = next.selection_follows_playhead;
        self.save_prefs();
        if auto_save_changed && let Some(p) = &self.persistence {
            p.set_prefs(self.prefs.auto_save.clone());
        }
        if proxies_changed {
            self.apply_proxies();
        }
        self.apply_settings(ctx);
        if audio_changed {
            self.reopen_audio();
        }
        if cache_changed {
            self.apply_media_cache();
        }
    }

    /// 설정을 적용한다(시작할 때와 확인을 눌렀을 때): 화면 언어, 코어의 편집 기본값, 레이블 색과 이름, 새 텍스트
    /// 레이어의 값, 오디오 출력 설정, 모양.
    pub(super) fn apply_settings(&mut self, ctx: &egui::Context) {
        self.apply_language();
        let settings = &self.prefs.settings;
        katarina_core::defaults::set(settings.edit_defaults());
        theme::set_labels(&settings.labels);
        super::graphics::set_text_defaults(&settings.graphics);
        katarina_media::set_output_config(self.output_config());
        let (num, den) = settings.media.timebase();
        katarina_media::probe::set_still_rate(num, den);
        if let Some(player) = &self.player {
            player.set_return_to_start(settings.timeline.return_to_beginning);
        }
        self.look = None;
        self.follow_appearance(ctx);
    }

    /// 편집 ▸ 언어 ▸ 그 언어: 설정 ▸ 일반 ▸ 인터페이스 언어에 남기고 바로 바꾼다(FilmCraft와 같다). 설정 파일에 쓰지
    /// 못해도 이번 실행에서는 바뀐다.
    pub(super) fn choose_language(&mut self, language: Language) {
        self.prefs.settings.general.interface_language = language.code().into();
        self.save_prefs();
        self.apply_language();
    }

    /// 설정 ▸ 일반 ▸ 인터페이스 언어를 화면 언어로. 시스템 언어면 운영체제가 알려 주는 언어들 가운데 화면이 가진 첫
    /// 언어, 없으면 영어다(FilmCraft와 같다). 다음 프레임부터 모든 글자가 그 언어다(macOS 메뉴 막대는 `NativeMenu::update`가
    /// 이름을 다시 붙인다).
    fn apply_language(&self) {
        let code = &self.prefs.settings.general.interface_language;
        let language =
            Language::parse(code).unwrap_or_else(|| Language::from_locales(&(self.services.system_languages)()));
        katarina_i18n::set_current(language);
    }

    /// 설정 ▸ 모양과 도구 설명을 egui에 맞춘다. 매 프레임 부른다: 모양 모드가 "시스템과 동기화"면 운영체제의 모양을,
    /// UI 배율이 정해져 있으면 화면의 배율이 바뀌는 것을 따라간다.
    pub(super) fn follow_appearance(&mut self, ctx: &egui::Context) {
        let a = &self.prefs.settings.appearance;
        let system_light = ctx.system_theme().map(|t| t == egui::Theme::Light);
        let look = Look {
            theme: a.shown_theme(system_light).to_string(),
            highlight: prefs::parse_hex(&a.highlight_color),
            contrast: a.accessible_contrast,
            animations: a.animations,
            tool_tips: self.prefs.settings.general.show_tool_tips,
        };
        if self.look.as_ref() != Some(&look) {
            theme::set_palette(ctx, Palette::new(&look.theme, look.highlight, look.contrast));
            theme::set_motion(ctx, look.animations, look.tool_tips);
            self.look = Some(look);
        }
        // UI 배율: 물리 픽셀/포인트를 고른 값으로(자동이면 운영체제의 배율 그대로).
        let scale = (a.ui_scale_factor(), ctx.native_pixels_per_point());
        if self.ui_scale != Some(scale) {
            if let (want, Some(native)) = scale
                && native > 0.0
            {
                ctx.set_zoom_factor(want.map_or(1.0, |want| want / native));
            }
            self.ui_scale = Some(scale);
        }
    }

    /// 타임라인이 따르는 설정(설정 ▸ 타임라인, 설정 ▸ 트림).
    pub(super) fn timeline_behaviour(&self) -> crate::timeline::Behaviour {
        use crate::timeline::AutoScroll;
        let s = &self.prefs.settings;
        crate::timeline::Behaviour {
            auto_scroll: match s.timeline.auto_scroll.as_str() {
                "noScroll" => AutoScroll::Off,
                "smoothScroll" => AutoScroll::Smooth,
                _ => AutoScroll::Page,
            },
            wheel_sideways: s.timeline.mouse_scrolling == "horizontal",
            snap_playhead: s.timeline.snap_playhead,
            roll_ripple: s.trim.selection_tool_roll_ripple,
        }
    }

    /// 설정 ▸ 오디오 하드웨어를 장치 출력 설정으로. "하드웨어를 문서 샘플 속도로 강제 시도"면 보는 시퀀스의 샘플
    /// 레이트로 연다.
    fn output_config(&self) -> OutputConfig {
        let h = &self.prefs.settings.audio_hardware;
        let document = self.project.sequence().map(|s| s.sample_rate());
        OutputConfig {
            host: h.device_class.clone(),
            device: h.default_output.clone(),
            buffer_size: h.buffer_size,
            sample_rate: if h.force_document_rate {
                document.unwrap_or(h.sample_rate)
            } else {
                h.sample_rate
            },
            map: [h.map_left, h.map_right].map(|c| u16::try_from(c).unwrap_or(0)),
        }
    }

    /// 오디오 장치를 새 설정으로 다시 연다(재생 중이면 그 자리에서 이어 간다).
    fn reopen_audio(&self) {
        katarina_media::set_output_config(self.output_config());
        // 소리를 내는 것은 프로그램과 소스 모니터뿐이다(멀티 카메라와 트림 모니터의 재생기는 소리가 없다).
        let players = [
            self.player.as_ref(),
            self.source.as_ref().and_then(|s| s.player.as_ref()),
        ];
        for player in players.into_iter().flatten() {
            player.reopen_audio();
        }
    }

    /// 미디어 캐시 폴더(설정 파일이 있는 앱 데이터 폴더 기준. 설정 파일이 없는 테스트는 고른 위치가 없으면 `None`).
    fn media_cache_dir(&self) -> Option<PathBuf> {
        let data = self.services.preferences.as_deref().and_then(Path::parent);
        crate::media_cache::dir(&self.prefs.settings.media_cache, data)
    }

    /// 저장하지 않은 프로젝트의 렌더 파일을 미디어 캐시에 두고 자동 삭제 정책을 적용한다(시작할 때와 미디어 캐시
    /// 설정을 바꿨을 때). 열린 프로젝트의 렌더 파일은 지우지 않는다.
    pub(super) fn apply_media_cache(&mut self) {
        let Some(dir) = self.media_cache_dir() else {
            return;
        };
        self.set_previews_root(crate::media_cache::previews_root(&dir));
        let keep = self.render_files_dir().to_path_buf();
        crate::media_cache::enforce(
            &dir,
            &self.prefs.settings.media_cache,
            Some(&keep),
            std::time::SystemTime::now(),
        );
    }

    /// 미디어 캐시 ▸ 삭제…: 열린 프로젝트의 렌더 파일을 빼고 모두 지운다.
    fn clean_media_cache(&mut self) -> (usize, u64) {
        let keep = self.render_files_dir().to_path_buf();
        self.media_cache_dir()
            .map_or((0, 0), |dir| crate::media_cache::clean(&dir, Some(&keep)))
    }
}

/// 창 맨 위의 제목 줄.
pub(super) fn title_bar(ui: &mut Ui, width: f32, title: &str) {
    let (bar, _) = ui.allocate_exact_size(vec2(width, 30.0), Sense::hover());
    ui.painter().rect_filled(
        bar,
        CornerRadius {
            nw: 10,
            ne: 10,
            sw: 0,
            se: 0,
        },
        theme::header_bg(),
    );
    ui.painter().text(
        bar.center(),
        Align2::CENTER_CENTER,
        title,
        theme::semibold(13.0),
        theme::text_dim(),
    );
}

/// 왼쪽의 쪽 목록. 다른 쪽을 골랐으면 `true`.
fn page_list(ui: &mut Ui, page: &mut PrefsPage, height: f32) -> bool {
    let (list, _) = ui.allocate_exact_size(vec2(LIST_W, height), Sense::hover());
    ui.painter().rect(
        list,
        2.0,
        theme::field_bg(),
        Stroke::new(1.0, theme::separator()),
        egui::StrokeKind::Inside,
    );
    let mut changed = false;
    for (i, p) in PrefsPage::ALL.into_iter().enumerate() {
        let row = Rect::from_min_size(list.min + vec2(1.0, 1.0 + i as f32 * ROW_H), vec2(LIST_W - 2.0, ROW_H));
        let r = ui.interact(row, egui::Id::unique(("preferences-page-row", p)), Sense::click());
        let chosen = *page == p;
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, chosen, p.title()));
        if chosen {
            ui.painter().rect_filled(row, 0.0, theme::row_alt());
        } else if r.hovered() {
            ui.painter().rect_filled(row, 0.0, theme::hover().gamma_multiply(0.6));
        }
        ui.painter().text(
            row.left_center() + vec2(8.0, 0.0),
            Align2::LEFT_CENTER,
            p.title(),
            theme::ui(12.5),
            if chosen { theme::text() } else { theme::text_dim() },
        );
        if r.clicked() && !chosen {
            *page = p;
            changed = true;
        }
    }
    changed
}

/// 열쇠(`timeline.still_image_duration`)의 값. 없으면 `null`.
fn get<'a>(values: &'a Value, key: &str) -> &'a Value {
    values
        .pointer(&format!("/{}", key.replace('.', "/")))
        .unwrap_or(&Value::Null)
}

fn put(values: &mut Value, key: &str, value: Value) {
    if let Some(slot) = values.pointer_mut(&format!("/{}", key.replace('.', "/"))) {
        *slot = value;
    }
}

/// 고르는 값의 글자(숫자로 남는 값도 글자로).
fn choice_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

fn rows(ui: &mut Ui, d: &mut PrefsDraft, list: &[Row], shown: &Shown, asks: &mut Asks) {
    for (i, row) in list.iter().enumerate() {
        // 레이블 쪽: 왼쪽에 레이블 색상, 오른쪽에 나머지(FilmCraft와 같다).
        if matches!(row, Row::Custom(Custom::LabelColors)) {
            let rest = list.get(i + 1..).unwrap_or_default();
            ui.horizontal_top(|ui| {
                ui.allocate_ui(vec2(250.0, 0.0), |ui| {
                    ui.vertical(|ui| label_colors(ui, d));
                });
                ui.add_space(12.0);
                ui.vertical(|ui| rows(ui, d, rest, shown, asks));
            });
            break;
        }
        match row {
            Row::Field(f) => draw_field(ui, d, f, asks),
            Row::Group(title, inner) => group(ui, t_dyn(title), |ui| rows(ui, d, inner, shown, asks)),
            Row::Note(text) => note(ui, t_dyn(text)),
            Row::CleanCache => {
                ui.horizontal(|ui| {
                    field_label(ui, t!("미디어 캐시 파일 제거"));
                    if ui.button(t!("삭제…")).clicked() {
                        asks.clean = true;
                    }
                });
            }
            Row::Custom(custom) => draw_custom(ui, d, *custom, shown),
        }
        ui.add_space(2.0);
    }
}

fn draw_custom(ui: &mut Ui, d: &mut PrefsDraft, custom: Custom, shown: &Shown) {
    match custom {
        Custom::AppearanceModes => appearance_modes(ui, d, shown.system_light),
        Custom::OutputMapping => {
            let ch = d.devices.as_ref().map_or(0, |(_, devices)| devices.output_channels);
            let l = get(&d.values, "audio_hardware.map_left").as_u64().unwrap_or(0) + 1;
            let r = get(&d.values, "audio_hardware.map_right").as_u64().unwrap_or(1) + 1;
            let dev = if ch > 0 {
                tf!(" (출력 채널 {ch}개)", ch)
            } else {
                String::new()
            };
            note(
                ui,
                &tf!(
                    "프로그램 왼쪽 → 장치 출력 {l}, 오른쪽 → 장치 출력 {r}{dev}. 장치 채널을 초과한 출력은 1, 2로 \
                     대체됩니다.",
                    l,
                    r,
                    dev
                ),
            );
        }
        Custom::AutoSaveStatus => {
            for line in shown.auto_save_status {
                note(ui, line);
            }
        }
        Custom::LabelColors => label_colors(ui, d),
        Custom::MediaCacheInfo => {
            if let Some((dir, files, bytes)) = &d.cache {
                let loc = dir.as_ref().map_or_else(
                    || t!("이 세션에서 사용할 수 없음").to_string(),
                    |d| d.display().to_string(),
                );
                let size = crate::media_cache::size_text(*bytes);
                note(ui, &tf!("현재: {loc} — 파일 {files}개, {size}", loc, files, size));
            }
        }
    }
}

/// 설정 ▸ 모양: 모양 모드와 그 아래 밝은 테마·어두운 테마 카드.
fn appearance_modes(ui: &mut Ui, d: &mut PrefsDraft, system_light: Option<bool>) {
    let key = "appearance.appearance_mode";
    let mode = choice_text(get(&d.values, key));
    ui.horizontal(|ui| {
        field_label(ui, t!("모양 모드"));
        if let Some(v) = combo(
            ui,
            key,
            t!("모양 모드"),
            &mode,
            &options(prefs::APPEARANCE_MODES),
            200.0,
        ) {
            put(&mut d.values, key, json!(v));
        }
    });
    let mode = choice_text(get(&d.values, key));
    let light_active = mode == "light" || (mode == "auto" && system_light == Some(true));
    ui.add_space(6.0);
    let width = ((ui.available_width() - 12.0) / 2.0).max(200.0);
    ui.horizontal_top(|ui| {
        theme_card(
            ui,
            d,
            "appearance.light_theme",
            t!("밝은 테마"),
            prefs::LIGHT_THEMES,
            light_active,
            width,
        );
        ui.add_space(4.0);
        theme_card(
            ui,
            d,
            "appearance.dark_theme",
            t!("어두운 테마"),
            prefs::DARK_THEMES,
            !light_active,
            width,
        );
    });
    ui.add_space(6.0);
}

/// 테마 카드: 제목(보이는 모드면 "활성")과 테마 단추들.
fn theme_card(ui: &mut Ui, d: &mut PrefsDraft, key: &str, title: &str, opts: prefs::Options, active: bool, width: f32) {
    let current = choice_text(get(&d.values, key));
    egui::Frame::new()
        .fill(theme::field_bg())
        .stroke(Stroke::new(
            1.0,
            if active { theme::accent() } else { theme::field_border() },
        ))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_width(width - 20.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(title).size(12.5).strong());
                    if active {
                        ui.label(RichText::new(t!("활성")).size(11.0).color(theme::accent()));
                    }
                });
                ui.add_space(4.0);
                for (v, l) in opts {
                    if ui.radio(current == *v, RichText::new(t_dyn(l)).size(12.5)).clicked() {
                        put(&mut d.values, key, json!(v));
                    }
                }
            });
        });
}

/// 설정 ▸ 레이블 ▸ 레이블 색상: 16가지의 이름과 색.
fn label_colors(ui: &mut Ui, d: &mut PrefsDraft) {
    group(ui, t!("레이블 색상"), |ui| {
        egui::Grid::new("preferences-label-colors")
            .num_columns(2)
            .spacing(vec2(10.0, 5.0))
            .show(ui, |ui| {
                for label in Label::ALL {
                    let id = prefs::label_id(label);
                    let name_key = format!("labels.colors.{id}.name");
                    let mut name = choice_text(get(&d.values, &name_key));
                    // 원래 이름(설정 파일에는 한국어로 남는다)은 지금 언어로 보인다. 고쳐야 남는다.
                    if name == label.title() {
                        name = t_dyn(label.title()).to_string();
                    }
                    let r = ui.add_sized(vec2(136.0, 22.0), egui::TextEdit::singleline(&mut name));
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::TextInput,
                            true,
                            tf!("{label} 이름", label = t_dyn(label.title())),
                        )
                    });
                    if r.changed() {
                        put(&mut d.values, &name_key, json!(name));
                    }
                    let color_key = format!("labels.colors.{id}.color");
                    let mut rgb = prefs::parse_hex(&choice_text(get(&d.values, &color_key))).unwrap_or(label.rgb());
                    let c = egui::color_picker::color_edit_button_srgb(ui, &mut rgb);
                    c.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            true,
                            tf!("{label} 색상", label = t_dyn(label.title())),
                        )
                    });
                    if c.changed() {
                        put(&mut d.values, &color_key, json!(prefs::hex(rgb)));
                    }
                    ui.end_row();
                }
            });
    });
}

/// 고를 수 있는 값과 지금 언어로 옮긴 이름.
fn options(opts: prefs::Options) -> Vec<(String, String)> {
    opts.iter()
        .map(|(v, l)| (v.to_string(), t_dyn(l).to_string()))
        .collect()
}

/// 목록 상자. 고른 값을 돌려준다.
fn combo(ui: &mut Ui, key: &str, label: &str, current: &str, opts: &[(String, String)], width: f32) -> Option<String> {
    let shown = opts
        .iter()
        .find(|o| o.0 == current)
        .map_or_else(|| current.to_string(), |o| o.1.clone());
    let mut chosen = None;
    let r = egui::ComboBox::from_id_salt(("preferences", key))
        .selected_text(RichText::new(shown).size(12.5))
        .width(width.min(ui.available_width()))
        .height(480.0)
        .show_ui(ui, |ui| {
            for (v, l) in opts {
                if ui.selectable_label(v == current, l).clicked() {
                    chosen = Some(v.clone());
                }
            }
        });
    r.response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, ui.is_enabled(), label));
    chosen
}

/// 오른쪽 맞춤 이름 칸.
fn field_label(ui: &mut Ui, text: &str) {
    let w = LABEL_W.min(ui.available_width() * 0.45);
    ui.allocate_ui_with_layout(vec2(w, 24.0), Layout::right_to_left(Align::Center), |ui| {
        if !text.is_empty() {
            ui.add(egui::Label::new(RichText::new(format!("{text}:")).size(12.5)).wrap());
        }
    });
}

fn unit(ui: &mut Ui, unit: &str) {
    if !unit.is_empty() {
        ui.label(RichText::new(unit).size(12.5));
    }
}

/// 숫자 칸. 바뀐 값을 돌려준다.
fn number(ui: &mut Ui, value: f64, range: (f64, f64), decimals: usize, name: &str) -> Option<f64> {
    let mut x = value;
    let speed = ((range.1 - range.0) / 2000.0).clamp(0.05, 1.0);
    let drag = egui::DragValue::new(&mut x)
        .range(range.0..=range.1)
        .speed(speed)
        .fixed_decimals(decimals);
    let r = ui.add_sized(vec2(84.0, 24.0), drag);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, ui.is_enabled(), name));
    (r.changed() && x != value).then_some(x)
}

/// 다른 켜고 끄는 항목에 딸린 항목은 그 항목이 꺼져 있으면, 뒤에 아무것도 없는 항목은 늘 흐리다.
fn field_enabled(f: &Field, values: &Value) -> bool {
    !f.unavailable && f.enabled_by.is_none_or(|k| get(values, k).as_bool().unwrap_or(true))
}

fn draw_field(ui: &mut Ui, d: &mut PrefsDraft, f: &Field, asks: &mut Asks) {
    let enabled = field_enabled(f, &d.values);
    let cur = get(&d.values, f.key).clone();
    let label = t_dyn(f.label);
    // 이름 없는 칸(트림의 오디오 오프셋)은 단위를 이름으로 읽어 준다.
    let name = match f.kind {
        Kind::Int { unit, .. } if f.label.is_empty() => t_dyn(unit),
        _ => label,
    };
    let drawn = ui.add_enabled_ui(enabled, |ui| {
        ui.horizontal(|ui| {
            if f.indent {
                ui.add_space(22.0);
            }
            match f.kind {
                Kind::Bool => {
                    // 긴 이름은 쪽 끝에서 줄을 바꾼다.
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    let mut on = cur.as_bool().unwrap_or(false);
                    if ui.checkbox(&mut on, RichText::new(label).size(12.5)).changed() {
                        put(&mut d.values, f.key, json!(on));
                    }
                }
                Kind::Int { min, max, unit: u } => {
                    field_label(ui, label);
                    if let Some(x) = number(ui, cur.as_f64().unwrap_or(min), (min, max), 0, name) {
                        put(&mut d.values, f.key, json!(x.round() as u64));
                    }
                    unit(ui, t_dyn(u));
                }
                Kind::Float {
                    min,
                    max,
                    decimals,
                    unit: u,
                } => {
                    field_label(ui, label);
                    if let Some(x) = number(ui, cur.as_f64().unwrap_or(min), (min, max), decimals, name) {
                        put(&mut d.values, f.key, json!(x));
                    }
                    unit(ui, t_dyn(u));
                }
                Kind::Duration { unit_key } => {
                    field_label(ui, label);
                    let u = choice_text(get(&d.values, unit_key));
                    let (range, decimals) = if u == "frames" {
                        ((1.0, 100_000.0), 0)
                    } else {
                        ((0.01, 3600.0), 2)
                    };
                    if let Some(x) = number(ui, cur.as_f64().unwrap_or(1.0), range, decimals, name) {
                        put(&mut d.values, f.key, json!(if u == "frames" { x.round() } else { x }));
                    }
                    let unit_name = tf!("{label} 단위", label);
                    if let Some(v) = combo(ui, unit_key, &unit_name, &u, &options(prefs::DURATION_UNITS), 90.0) {
                        put(&mut d.values, unit_key, json!(v));
                    }
                }
                Kind::Choice(opts) => {
                    field_label(ui, label);
                    if let Some(v) = combo(ui, f.key, label, &choice_text(&cur), &options(opts), 300.0) {
                        // 숫자로 남는 값(버퍼 크기, 샘플 레이트)은 숫자로.
                        let x = if cur.is_number() {
                            v.parse::<u64>().map_or_else(|_| json!(v), Value::from)
                        } else {
                            json!(v)
                        };
                        put(&mut d.values, f.key, x);
                    }
                }
                Kind::Device(list) => {
                    field_label(ui, label);
                    let devices = d
                        .devices
                        .as_ref()
                        .map(|(_, devices)| devices.clone())
                        .unwrap_or_default();
                    let names = match list {
                        Devices::Hosts => devices.hosts,
                        Devices::Inputs => devices.inputs,
                        Devices::Outputs => devices.outputs,
                    };
                    let mut opts = vec![(String::new(), t!("시스템 기본값").to_string())];
                    opts.extend(names.into_iter().map(|n| (n.clone(), n)));
                    if let Some(v) = combo(ui, f.key, label, &choice_text(&cur), &opts, 300.0) {
                        put(&mut d.values, f.key, json!(v));
                    }
                }
                Kind::Label => {
                    field_label(ui, label);
                    let current = choice_text(&cur);
                    let shown = |l: Label| {
                        let name = choice_text(get(&d.values, &format!("labels.colors.{}.name", prefs::label_id(l))));
                        let name = name.trim();
                        // 원래 이름은 지금 언어로.
                        if name.is_empty() || name == l.title() {
                            t_dyn(l.title()).to_string()
                        } else {
                            name.to_string()
                        }
                    };
                    let opts: Vec<(String, String)> =
                        Label::ALL.iter().map(|l| (l.name().to_string(), shown(*l))).collect();
                    if let Some(l) = Label::ALL.into_iter().find(|l| l.name() == current) {
                        let (swatch, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                        let key = format!("labels.colors.{}.color", prefs::label_id(l));
                        let [r, g, b] = prefs::parse_hex(&choice_text(get(&d.values, &key))).unwrap_or(l.rgb());
                        ui.painter().rect_filled(swatch, 2.0, Color32::from_rgb(r, g, b));
                    }
                    if let Some(v) = combo(ui, f.key, label, &current, &opts, 160.0) {
                        put(&mut d.values, f.key, json!(v));
                    }
                }
                Kind::Font | Kind::Path => {
                    field_label(ui, label);
                    let mut text = choice_text(&cur);
                    let path = matches!(f.kind, Kind::Path);
                    let hint = if path {
                        t!("기본 위치")
                    } else {
                        t!("글꼴 패밀리")
                    };
                    let width = if path {
                        (ui.available_width() - 90.0).clamp(60.0, 300.0)
                    } else {
                        ui.available_width().clamp(60.0, 220.0)
                    };
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut text)
                            .desired_width(width)
                            .hint_text(hint),
                    );
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, ui.is_enabled(), label));
                    if r.changed() {
                        put(&mut d.values, f.key, json!(text));
                    }
                    if path && ui.button(t!("찾아보기…")).clicked() {
                        asks.browse = Some(f.key);
                    }
                }
                Kind::Color => {
                    field_label(ui, label);
                    color_field(ui, d, f.key, label);
                }
            }
        })
    });
    if f.unavailable {
        drawn
            .response
            .on_disabled_hover_text(t!("아직 사용할 수 없는 설정입니다."));
    }
}

/// 색 견본(누르면 색 고르기)과 `#rrggbb` 글자.
fn color_field(ui: &mut Ui, d: &mut PrefsDraft, key: &str, label: &str) {
    let hex = choice_text(get(&d.values, key));
    let mut rgb = prefs::parse_hex(&hex).unwrap_or([128, 128, 128]);
    let r = egui::color_picker::color_edit_button_srgb(ui, &mut rgb);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    if r.changed() {
        put(&mut d.values, key, json!(prefs::hex(rgb)));
    }
    // 고치는 동안에는 친 글자를 그대로 보이고(아직 색이 아니어도), 색이 될 때마다 남긴다. 떠나면 남긴 색을 보인다.
    let draft_id = egui::Id::unique(("preferences-hex", key));
    let mut text = ui.data(|m| m.get_temp::<String>(draft_id)).unwrap_or(hex);
    let t = ui.add(
        egui::TextEdit::singleline(&mut text)
            .desired_width(70.0)
            .font(egui::TextStyle::Monospace),
    );
    t.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tf!("{label} 16진수", label)));
    if t.has_focus() {
        ui.data_mut(|m| m.insert_temp(draft_id, text.clone()));
    } else {
        ui.data_mut(|m| m.remove::<String>(draft_id));
    }
    if t.changed()
        && let Some(c) = prefs::parse_hex(&text)
    {
        put(&mut d.values, key, json!(prefs::hex(c)));
    }
}

/// 프리미어의 묶음 상자: 1px 둥근 테두리, 제목은 위 테두리에 걸친다.
fn group(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    ui.add_space(10.0);
    let r = egui::Frame::new()
        .stroke(Stroke::new(1.0, theme::field_border()))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(egui::Margin {
            left: 14,
            right: 14,
            top: 16,
            bottom: 10,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            add(ui);
        });
    let rect = r.response.rect;
    let galley = ui
        .painter()
        .layout_no_wrap(title.to_string(), theme::ui(12.0), theme::text_dim());
    let at = rect.left_top() + vec2(12.0, -galley.size().y / 2.0);
    ui.painter().rect_filled(
        Rect::from_min_size(at - vec2(4.0, 0.0), galley.size() + vec2(8.0, 0.0)),
        0.0,
        theme::panel_bg(),
    );
    ui.painter().galley(at, galley, theme::text_dim());
    ui.add_space(4.0);
}

fn note(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(11.5).color(theme::text_dim())).wrap());
}
