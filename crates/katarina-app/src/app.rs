//! 앱 상태와 화면 구성.
//!
//! 화면은 FilmCraft의 편집 화면과 같다. 위에 상단 바, 가운데에 모드별 화면(가져오기 / 편집 패널
//! 배치 / 내보내기), 아래에 상태 표시줄이 있다.
//!
//! 편집 규칙은 `katarina_core::Project`가, 재생은 `katarina_media::Player`가,
//! 내보내기는 `katarina_export::ExportJob`이 맡는다. 여기서는 입력을 그들에게
//! 전달하고 결과를 그린다.
//!
//! **재생 중 편집 정책**: 편집(분할·삭제)과 재생 헤드 이동, 가져오기·내보내기
//! 대화상자는 모두 재생을 먼저 멈춘 뒤 실행한다.
//!
//! **저장하지 않은 변경**: 새 프로젝트, 프로젝트 열기, 종료(창 닫기 포함) 전에 저장할지 묻는다.
//! 저장하지 않은 변경은 작업 스레드가 복구 사본과 자동 저장본으로 남기고([`crate::autosave`]), 앱이
//! 비정상 종료되면 다음 실행에서 복구할지 묻는다(`recovery`).

mod about;
mod ai_menu;
mod attributes_dialog;
mod audio_channels_dialog;
mod automate_dialog;
mod cinema;
mod color_panel;
mod comparison;
mod effect_controls;
mod effect_controls_graph;
mod effect_controls_keys;
mod effect_controls_masks;
mod effects_panel;
mod essential_sound;
mod export_page;
mod export_queue;
mod extract_audio;
mod field_dialog;
mod file_drop;
mod file_export;
mod find;
mod fonts_dialog;
mod frame_export;
mod frame_hold_dialog;
mod gain_dialog;
mod graphics;
mod graphics_overlay;
mod graphics_panel;
mod guide_dialog;
mod help;
mod in_use;
mod ingest;
mod interchange_export;
mod interpret_dialog;
mod link_media;
mod marker_dialog;
mod markers_panel;
mod mask_overlay;
mod media_browser;
mod mixer;
mod modes;
mod motion_path;
mod multicam;
mod nest_dialog;
mod normalize_mix;
mod panels;
mod preferences;
mod preset_dialogs;
mod preset_manager;
mod preset_play;
mod preset_previews;
mod presets_panel;
mod project_items;
mod project_manager;
mod project_panel;
mod project_settings;
mod project_templates;
mod proxies;
mod quick_export;
mod recovery;
mod remix;
mod rename_dialog;
mod render_files;
mod scene_dialog;
mod scopes_panel;
mod sequence_dialog;
mod sequence_tools;
mod shortcuts_dialog;
mod shorts;
mod source;
mod speed_dialog;
mod subclip_dialog;
mod synthetic;
mod templates;
mod text_panel;
mod text_properties_dialog;
mod timecode_dialog;
mod timeline_import;
mod tracks_dialog;
mod transcript_tab;
mod transition_dialog;
mod trim_monitor;
mod voice_over;
mod workspaces;
mod youtube_upload;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};

use eframe::egui::{
    self, Event, Key, KeyboardShortcut, Modifiers, Pos2, Rect, RichText, Sense, TextureHandle, Ui, pos2, vec2,
};
use katarina_core::exchange::Format;
use katarina_core::{
    AssetId, CaptionId, ClipId, Clipboard, EditCommand, EffectEdit, Effects, MarkerId, MarkerOwner, MediaAsset,
    MediaInfo, Project, SeqFrame, TrackId, TrackKind, TransitionId, TransitionKind,
};
use katarina_export::{ExportJob, ExportSettings, ExportStatus};
use katarina_i18n::{t, t_dyn, tf};
use katarina_media::{
    AudioBackend, AudioInput, AudioStatus, Encoders, FfmpegTools, Player, ProbeError, Snapshot, ToolError, VideoFrame,
    probe_cancellable,
};

use crate::dock::{self, Panel};
use crate::header::{self, Header, Mode};
use crate::menu::{self, Command};
use crate::meters::AudioMeters;
use crate::monitor::{MonitorEvent, MonitorKind, MonitorView};
use crate::overview::OverviewCache;
use crate::prefs::Prefs;
use crate::project_file;
use crate::text;
use crate::theme;
use crate::timeline::{TimelineView, Tool};
use crate::transform_box::{MotionEvent, MotionTarget};
use crate::update;

/// 가져올 파일을 사용자가 고른다.
pub type PickImport = Box<dyn FnMut() -> Option<PathBuf>>;
/// 저장할 위치를 사용자가 고른다. 인자는 제안하는 폴더와 파일 이름.
pub type PickExport = Box<dyn FnMut(&Path) -> Option<PathBuf>>;
/// 열 프로젝트 파일을 사용자가 고른다.
pub type PickProject = Box<dyn FnMut() -> Option<PathBuf>>;
/// 프로젝트를 저장할 곳을 사용자가 고른다. 인자는 제안하는 파일 이름.
pub type PickProjectDestination = Box<dyn FnMut(&str) -> Option<PathBuf>>;
/// 파일 여러 개를 사용자가 고른다(취소하면 비어 있다).
pub type PickFiles = Box<dyn FnMut() -> Vec<PathBuf>>;
/// 내보낼 파일을 쓸 곳을 사용자가 고른다. 인자는 파일 종류 이름, 확장자, 제안하는 파일 이름.
pub type PickSaveFile = Box<dyn FnMut(&str, &str, &str) -> Option<PathBuf>>;
/// 새 버전이 있는지 GitHub에 묻는다. 시작할 때, 그 뒤로는 새 버전을 찾을 때까지 [`Services::update_interval`]마다,
/// 그리고 도움말 ▸ 업데이트 확인…을 누르면 작업 스레드에서 부른다. 인자가 켜지면 하던 일을 멈추고 돌아와야 한다.
pub type CheckUpdate = fn(&AtomicBool) -> update::UpdateStatus;
/// 새 버전을 받아 지금 앱 자리에 설치하고, 다시 시작할 때 부를 일을 돌려준다. 알림의 "업데이트"를 누르면 작업
/// 스레드에서 부른다. 첫 인자로 받은 비율(0–1)을 알리고, 둘째 인자가 켜지면 멈춘다. 오류는 알림에 보인다.
pub type InstallUpdate = fn(&dyn Fn(f32), &AtomicBool) -> Result<update::Relaunch, String>;
/// 운영체제에서 사용자가 고른 언어들(`ko-KR`, `en-US` 꼴, 앞의 것이 먼저). 설정 ▸ 일반 ▸ 인터페이스 언어가 시스템
/// 언어일 때 화면 언어를 고르는 데 쓴다.
pub type SystemLanguages = fn() -> Vec<String>;

/// 문제를 신고하는 곳.
const ISSUES_PAGE: &str = "https://github.com/ckdqja135/katarina/issues";
/// 상태 표시줄의 높이.
const STATUS_HEIGHT: f32 = 20.0;

/// 앱이 바깥 세계에 의존하는 부분. 테스트에서는 대화상자, 오디오 장치(출력과 입력), 업데이트 확인을 대체한다.
pub struct Services {
    pub pick_import: PickImport,
    /// 내보낼 폴더를 고른다(내보내기 화면의 위치 "…"). 인자는 지금 위치.
    pub pick_export_folder: PickExport,
    pub pick_open_project: PickProject,
    pub pick_save_project: PickProjectDestination,
    /// 색 보정의 LUT 파일(.cube)을 고른다.
    pub pick_lut: PickProject,
    /// 설치할 그래픽 템플릿 파일(.kgt)을 고른다.
    pub pick_template: PickProject,
    /// 가져올 내보내기 사전 설정 파일(.json)을 고른다.
    pub pick_preset_import: PickProject,
    /// 내보낼 사전 설정 파일을 쓸 곳을 고른다. 인자는 제안하는 파일 이름.
    pub pick_preset_export: PickProjectDestination,
    /// 가져올 효과 사전 설정 파일들(.prfpset, .json)을 고른다.
    pub pick_effect_presets: PickFiles,
    /// 효과 사전 설정을 내보낼 파일을 고른다. 인자는 제안하는 파일 이름.
    pub pick_effect_preset_export: PickProjectDestination,
    /// 파일 ▸ 내보내기의 EDL·ALE·자막 파일을 쓸 곳을 고른다.
    pub pick_save_file: PickSaveFile,
    /// 파일 ▸ 내보내기 ▸ 유튜브 ▸ 외부 영상 파일 내보내기…로 올릴 영상 파일을 고른다.
    pub pick_video: PickProject,
    /// 사용자 그래픽 템플릿 폴더. `None`이면 내장 템플릿만 쓴다(테스트).
    pub templates: Option<PathBuf>,
    pub audio: AudioBackend,
    /// 보이스오버를 녹음하는 오디오 입력(마이크).
    pub audio_input: Box<dyn AudioInput>,
    /// 내보내기 화면의 처음 설정.
    pub export: ExportSettings,
    /// 저장하지 않은 프로젝트를 내보낼 기본 폴더(FilmCraft와 같이 동영상 폴더, 없으면 홈).
    pub export_folder: Option<PathBuf>,
    pub check_update: CheckUpdate,
    pub install_update: InstallUpdate,
    /// 작업하는 동안 새 버전을 다시 묻는 간격.
    pub update_interval: std::time::Duration,
    /// macOS 시스템 메뉴 막대를 쓴다. 쓰지 않으면 메뉴를 창 안 상단 바에 그린다.
    pub native_menu: bool,
    /// 설정 파일(최근 프로젝트). `None`이면 파일에 남기지 않는다(테스트).
    pub preferences: Option<PathBuf>,
    /// 파일을 그 종류의 기본 앱으로 연다(편집 ▸ 원본 편집).
    pub open_path: OpenPath,
    /// AI 설정의 API 키를 두는 곳(운영체제 키체인).
    pub keys: Arc<dyn crate::ai::KeyStore>,
    /// AI 서비스와 유튜브에 요청을 보내는 것(curl).
    pub http: Arc<dyn crate::ai::Http>,
    /// 유튜브 로그인의 갱신 토큰과 OAuth 클라이언트 보안 비밀번호를 두는 곳(운영체제 키체인, AI 키와 다른 항목).
    pub youtube_secrets: Arc<dyn crate::youtube::SecretStore>,
    /// 운영체제의 언어 목록([`crate::locale::system_languages`]). 테스트는 한국어를 돌려주어 늘 한국어로 돈다.
    pub system_languages: SystemLanguages,
}

/// 파일을 기본 앱으로 여는 것.
pub type OpenPath = Box<dyn FnMut(&Path)>;

/// 모니터 보기의 재생·일시 정지 해상도를 플레이어에 알린다.
impl KatarinaApp {
    /// 보기 ▸ 프록시 전환을 모든 모니터의 재생기에 알린다.
    fn apply_proxies(&self) {
        let on = self.prefs.proxies;
        let players = [
            self.player.as_ref(),
            self.source.as_ref().and_then(|s| s.player.as_ref()),
            self.cameras.as_ref().and_then(multicam::CameraView::player),
            self.comparison.as_ref().map(comparison::Comparison::player),
        ];
        for player in players.into_iter().flatten() {
            player.set_proxies(on);
        }
        self.trim_view.set_proxies(on);
    }
}

fn set_resolutions(player: &Player, view: &MonitorView) {
    let (play, paused) = view.divisors();
    player.set_playback_resolution(play);
    player.set_paused_resolution(paused);
}

/// 파일을 운영체제가 정한 기본 앱으로 연다. 셸을 거치지 않는다(파일 이름의 `&`·`%` 같은 글자가 명령이 되지 않게).
fn open_in_default_app(path: &Path) {
    #[cfg(target_os = "windows")]
    let result = {
        use std::os::windows::process::CommandExt;
        // 탐색기는 쉼표를 옵션 구분으로 읽으므로 경로를 따옴표로 감싼다(Windows 경로에는 따옴표가 없다).
        let mut quoted = std::ffi::OsString::from("\"");
        quoted.push(path);
        quoted.push("\"");
        std::process::Command::new("explorer").raw_arg(quoted).spawn()
    };
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").arg(path).spawn();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let result = std::process::Command::new("xdg-open").arg(path).spawn();
    if let Err(error) = result {
        log::warn!("could not open {}: {error}", path.display());
    }
}

/// 가져오기 대화상자에서 고를 수 있는 파일(받는 형식은 FilmCraft와 같다).
/// 유튜브에 올릴 영상 파일 대화상자의 형식(가져오기의 영상 형식).
const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "webm", "avi", "mxf", "ts", "mts", "m2ts", "mpg", "mpeg", "vob", "ogv",
];

const IMPORT_EXTENSIONS: &[&str] = &[
    // 영상
    "mp4", "m4v", "mov", "mkv", "webm", "avi", "mxf", "ts", "mts", "m2ts", "mpg", "mpeg", "vob", "ogv",
    // 사진(GIF는 움직이면 영상)
    "png", "jpg", "jpeg", "tif", "tiff", "bmp", "webp", "gif", // 소리
    "wav", "mp3", "flac", "m4a", "aif", "aiff", "ogg", "oga", "opus", // 자막
    "srt",
];

/// 가져오기 대화상자의 형식: 미디어, 자막과 타임라인 문서(Final Cut Pro XML, FCPXML, OTIO, AAF, OMF).
fn import_extensions() -> Vec<&'static str> {
    IMPORT_EXTENSIONS
        .iter()
        .copied()
        .chain(Format::ALL.map(Format::extension))
        .chain(timeline_import::Binary::ALL.map(timeline_import::Binary::extension))
        .collect()
}

/// 원본 편집으로 열어도 되는 파일: 디스크에 있고 가져올 수 있는 형식인 것. 프로젝트 파일이 가리키는 실행 파일이나
/// 주소는 열지 않는다.
fn openable(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| IMPORT_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

impl Services {
    /// 운영체제의 파일 대화상자, 기본 오디오 장치, 메뉴 막대.
    pub fn native() -> Self {
        Self {
            pick_import: Box::new(|| {
                rfd::FileDialog::new()
                    .set_title(t!("가져오기"))
                    .add_filter(t!("미디어 파일"), &import_extensions())
                    .pick_file()
            }),
            pick_export_folder: Box::new(|folder| {
                rfd::FileDialog::new()
                    .set_title(t!("위치"))
                    .set_directory(folder)
                    .pick_folder()
            }),
            pick_open_project: Box::new(|| {
                rfd::FileDialog::new()
                    .set_title(t!("프로젝트 열기"))
                    .add_filter(t!("Katarina 프로젝트"), &[project_file::EXTENSION])
                    .pick_file()
            }),
            pick_save_project: Box::new(|name| {
                rfd::FileDialog::new()
                    .set_title(t!("다른 이름으로 저장"))
                    .add_filter(t!("Katarina 프로젝트"), &[project_file::EXTENSION])
                    .set_file_name(name)
                    .save_file()
            }),
            pick_lut: Box::new(|| {
                rfd::FileDialog::new()
                    .set_title(t!("LUT 찾아보기"))
                    .add_filter(t!("LUT 파일"), &["cube"])
                    .pick_file()
            }),
            pick_template: Box::new(|| {
                rfd::FileDialog::new()
                    .set_title(t!("모션 그래픽 템플릿 설치"))
                    .add_filter(t!("Katarina 그래픽 템플릿"), &[katarina_core::template::EXTENSION])
                    .pick_file()
            }),
            pick_preset_import: Box::new(|| {
                rfd::FileDialog::new()
                    .set_title(t!("내보내기 사전 설정 가져오기"))
                    .add_filter(t!("내보내기 사전 설정"), &["json"])
                    .pick_file()
            }),
            pick_preset_export: Box::new(|name| {
                rfd::FileDialog::new()
                    .set_title(t!("내보내기 사전 설정 내보내기"))
                    .add_filter(t!("내보내기 사전 설정"), &["json"])
                    .set_file_name(name)
                    .save_file()
            }),
            pick_effect_presets: Box::new(|| {
                rfd::FileDialog::new()
                    .set_title(t!("프리셋 가져오기"))
                    .add_filter(t!("프리셋"), &["prfpset", crate::effect_presets::EXTENSION])
                    .pick_files()
                    .unwrap_or_default()
            }),
            pick_effect_preset_export: Box::new(|name| {
                rfd::FileDialog::new()
                    .set_title(t!("프리셋 내보내기"))
                    .add_filter(t!("프리셋"), &[crate::effect_presets::EXTENSION])
                    .set_file_name(name)
                    .save_file()
            }),
            pick_save_file: Box::new(|kind, ext, name| {
                rfd::FileDialog::new()
                    .set_title(t!("내보내기"))
                    .add_filter(kind, &[ext])
                    .set_file_name(name)
                    .save_file()
            }),
            pick_video: Box::new(|| {
                rfd::FileDialog::new()
                    .set_title(t!("유튜브에 올릴 영상 파일"))
                    .add_filter(t!("영상 파일"), VIDEO_EXTENSIONS)
                    .pick_file()
            }),
            templates: crate::prefs::default_path().and_then(|p| p.parent().map(|d| d.join("Graphics Templates"))),
            audio: AudioBackend::Device,
            audio_input: Box::new(katarina_media::DeviceInput::new()),
            export: ExportSettings::default(),
            export_folder: movies_folder(),
            check_update: update::check,
            install_update: update::install,
            update_interval: update::INTERVAL,
            open_path: Box::new(open_in_default_app),
            native_menu: cfg!(target_os = "macos"),
            preferences: crate::prefs::default_path(),
            keys: Arc::new(crate::ai::Keychain),
            http: Arc::new(crate::ai::curl::Curl),
            youtube_secrets: Arc::new(crate::youtube::Keychain),
            system_languages: crate::locale::system_languages,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageKind {
    Info,
    Success,
    Error,
}

/// 상태 표시줄에 띄우는 알림.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub kind: MessageKind,
    pub text: String,
}

/// 화면에서 일어난 일. 그리는 동안 모아 두었다가 그린 뒤에 처리한다.
enum Action {
    Command(Command),
    Mode(Mode),
    StartExport,
    /// 지금 입력의 내보내기를 대기열 끝에 더한다.
    SendToQueue,
    /// 빠른 내보내기 창을 열거나 닫는다(창의 왼쪽 위).
    QuickExport(eframe::egui::Pos2),
    CancelImport,
    CancelExtraction,
    /// 소리로 맞추기 취소.
    CancelAudioSync,
    /// 믹스 트랙 정규화의 피크 재기 취소.
    CancelNormalizeMix,
    CancelProxies,
    /// 상태 표시줄의 수집 복사 취소.
    CancelIngest,
    CancelRender,
    CancelProjectManager,
    /// 상태 표시줄: AAF·OMF 내보내기 취소.
    CancelInterchangeExport,
    /// 리믹스의 음악 분석을 멈춘다.
    CancelRemix,
    /// 진행 중인 장면 편집 감지를 멈춘다.
    CancelSceneDetection,
    /// 받아쓰기·추임새 판단을 멈춘다.
    CancelAi,
    /// 유튜브 올리기(내보내기 포함)를 멈춘다.
    CancelYoutube,
    /// 클립을 분석하는 효과의 분석을 멈춘다(다시 분석할 때까지 그 효과는 아무것도 하지 않는다).
    CancelAnalysis,
    ResumeAnalysis,
    CancelExport,
    Seek(SeqFrame),
    Step(i64),
    /// 고른 클립을 이것으로 바꾼다.
    Select(Vec<ClipId>),
    /// 편집점을 고른다(`true`면 더하거나 뺀다).
    SelectEditPoint(katarina_core::EditPoint, bool),
    /// 키프레임들을 복사한다(`cut`이면 지운다).
    CopyKeys {
        keys: Vec<katarina_core::keyframe_edit::KeyRef>,
        cut: bool,
    },
    /// 복사한 키프레임을 효과 컨트롤의 클립들에 붙여 넣는다.
    PasteKeys,
    /// 트랙의 이 자리에 있는 빈 구간을 고른다.
    SelectGap(TrackId, SeqFrame),
    /// 전환을 고른다(`true`면 더하거나 뺀다).
    SelectTransition(TransitionId, bool),
    /// 효과 패널에서 전환을 끌기 시작했다(타임라인에 놓을 수 있다).
    DragTransition(TransitionKind),
    /// 효과 패널에서 효과를 끌기 시작했다(타임라인의 클립에 놓을 수 있다).
    DragFx(katarina_core::FxKind),
    /// 효과 패널에서 효과 사전 설정을 끌기 시작했다(타임라인의 클립이나 효과 컨트롤에 놓을 수 있다).
    DragPreset(Box<katarina_core::EffectPreset>),
    /// 효과 사전 설정을 고른 클립들에 적용한다.
    ApplyPreset(Box<katarina_core::EffectPreset>),
    /// 프리셋 패널에서 칸을 한 번 눌렀다: 프로그램 모니터에서 미리보거나 미리보기를 끝낸다.
    PreviewPreset(Box<katarina_core::EffectPreset>),
    /// 효과 패널 ▸ 사전 설정 가져오기…
    ImportEffectPresets,
    /// 상태 표시줄의 "업데이트": 새 버전을 앱 안에서 받아 설치한다.
    UpdateApp,
    /// 상태 표시줄의 "다시 시작": 설치한 새 버전으로 다시 시작한다.
    RestartToUpdate,
    /// 효과 사전 설정을 파일로 내보낸다.
    ExportEffectPreset(Box<katarina_core::EffectPreset>),
    /// 사용자 효과 사전 설정(폴더 ▸ 이름)을 지운다.
    DeleteEffectPreset(String),
    /// 사용자 효과 사전 설정(폴더 ▸ 이름)의 이름 바꾸기 대화상자를 연다.
    RenameEffectPreset(String),
    /// 사용자 효과 사전 설정(폴더 ▸ 이름)의 이름을 바꾼다.
    SetEffectPresetName(String, String),
    /// 효과 컨트롤 ▸ 사전 설정 저장… 대화상자를 연다(클립, 처음에 고른 효과).
    SavePreset(ClipId, preset_dialogs::Part),
    /// 그래픽 템플릿(id)을 놓는다: 자리(없으면 재생 헤드), 트랙(없으면 자동).
    ApplyTemplate(String, Option<SeqFrame>, Option<katarina_core::TrackId>),
    /// 타임라인에 끌어 온 템플릿을 놓는다.
    DropTemplate(SeqFrame, Option<katarina_core::TrackId>),
    /// 사용자 그래픽 템플릿(id)을 지운다.
    RemoveTemplate(String),
    /// 효과 컨트롤에서 효과의 매개변수를 바꾼다. `dragging`이면 끄는 중이라 같은 끌기의 앞 변경에 합친다.
    SetFx {
        clip: ClipId,
        index: usize,
        values: Vec<i32>,
        reset: bool,
        dragging: bool,
    },
    /// 색 보정 패널에서 곡선·휠·LUT을 바꾼다. `dragging`이면 같은 끌기의 앞 변경에 합친다.
    SetFxExtra {
        clip: ClipId,
        index: usize,
        param: usize,
        extra: Option<katarina_core::Extra>,
        dragging: bool,
    },
    /// 그래픽 레이어를 더하거나 바꾼다.
    Graphic(graphics::GraphicAction),
    /// 색 보정의 LUT 파일을 찾아 넣는다.
    BrowseLut {
        clip: ClipId,
        index: usize,
        param: usize,
    },
    /// 전환 지속 시간 설정을 연다.
    TransitionDuration(TransitionId),
    /// 효과 컨트롤의 값을 바꾼다. `dragging`이면 끄는 중이라 같은 끌기의 앞 변경에 합친다.
    SetEffects {
        clip: ClipId,
        effects: Effects,
        edit: EffectEdit,
        dragging: bool,
    },
    /// 효과 컨트롤에서 값을 끌기 시작했다(다음 변경은 새 단계).
    EffectsDragStarted,
    /// 모션을 고르거나(프로그램 모니터에 그 클립의 모션 상자) 놓는다.
    SelectMotion(Option<ClipId>),
    /// 불투명도 마스크를 고르거나 만들거나 고친다(효과 컨트롤, 프로그램 모니터).
    Mask(mask_overlay::MaskAction),
    /// 자막을 고른다(`true`면 더하거나 뺀다).
    SelectCaption(CaptionId, bool),
    /// 텍스트 패널에서 자막 글을 고친다.
    EditCaption(CaptionId),
    /// 원본을 소스 모니터에 연다.
    OpenSource(AssetId),
    /// 시퀀스를 타임라인에 열어 앞에 내놓는다(프로젝트 패널에서 두 번 누름, 탭 누름).
    OpenSequence(AssetId),
    /// 시퀀스의 탭을 닫는다.
    CloseSequence(AssetId),
    /// 타임라인 클립을 소스 모니터에 연다.
    OpenClipInSource(ClipId),
    /// 모니터에서 누르거나 끈 것.
    Monitor(MonitorKind, MonitorEvent),
    /// 타임라인에서 끌거나 누른 편집.
    Edit(Box<EditCommand>),
    /// 끄는 동안의 편집(참이면 첫 변경, 아니면 앞 변경에 합친다).
    EditDrag(Box<EditCommand>, bool),
    /// 효과 컨트롤의 값 편집. 참이면 끄는 중이라 같은 끌기([`Action::EffectsDragStarted`] 뒤)의 앞 변경에 합친다.
    EditEffect(Box<EditCommand>, bool),
    /// 프로젝트 패널에서 항목을 눌렀다: 누른 방법대로 고른다(대표는 삽입·덮어쓰기에 쓴다).
    ChooseAsset(AssetId, Pick),
    /// 프로젝트 패널에서 원본을 끌기 시작했다(타임라인에 놓을 수 있다).
    DragAsset(AssetId),
    /// 고른 프로젝트 항목 여럿을 타임라인에 끌어 놓았다: 놓기 명령의 자리에 항목들을 이어 놓는다.
    PlaceItems(Box<EditCommand>, Vec<AssetId>),
    /// 이번 프레임에 창에 놓은 파일들을 가져온다(타임라인에 놓았으면 그 자리에 놓는다).
    DropFiles(Option<file_drop::Place>),
    /// 프로젝트 패널 항목의 이름 바꾸기 대화상자를 연다.
    RenameItem(AssetId),
    /// 색상 매트의 색을 고르는 창을 연다.
    MatteColor(AssetId),
    /// 프로젝트 패널 항목을(고른 것 가운데 하나면 고른 것 모두를) 복제한다(사본을 고른다).
    DuplicateItem(AssetId),
    /// 프로젝트 항목 메뉴의 레이블: 그 항목(고른 항목 안이면 고른 항목 모두).
    LabelItem(AssetId, katarina_core::Label),
    /// 프로젝트 패널 항목을(고른 것 가운데 하나면 고른 것 모두를) 지운다. 시퀀스에서 쓰이면 먼저 묻는다.
    ClearItem(AssetId),
    /// 프로젝트 패널이 이 빈을(`None`이면 맨 위를) 보게 한다.
    ShowBin(Option<AssetId>),
    /// 프로젝트 패널이 이 검색 빈의 내용을 보게 한다.
    OpenSearchBin(AssetId),
    /// 검색 빈을 지운다.
    DeleteSearchBin(AssetId),
    /// 빈을 프로젝트 패널의 새 탭에서 연다.
    OpenBinTab(AssetId),
    /// 항목의 메뉴: 그 항목으로 하위 클립 만들기…·하위 클립 편집…·마스터 클립으로 변환.
    MakeSubclip(AssetId),
    EditSubclip(AssetId),
    ConvertToMaster(AssetId),
    /// 프로젝트 패널의 n번째 탭(0은 프로젝트 탭)을 고른다.
    SwitchBinTab(usize),
    /// 프로젝트 패널의 n번째 빈 탭을 닫는다.
    CloseBinTab(usize),
    /// 프로젝트 항목들을 빈으로(`None`이면 맨 위로) 옮긴다.
    MoveToBin(Vec<AssetId>, Option<AssetId>),
    /// 작업 내역의 n번째 단계까지 반영한 상태로 간다.
    HistoryTo(usize),
    /// 마커 편집 대화상자를 연다.
    EditMarker(MarkerOwner, MarkerId),
    /// 보이스오버 녹음을 시작하거나(그 트랙, 없으면 녹음 활성 트랙 등) 녹음 중인 것을 멈춘다.
    RecordVoiceOver(Option<TrackId>),
    /// 리믹스 도구: 음악 클립을 이 길이(프레임)로 리믹스한다.
    RemixTo(ClipId, i64),
    Answer(Answer),
    DismissMessage,
    RetryTools,
}

/// 프로젝트 패널의 항목을 누른 방법.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    /// 그냥 눌렀다: 그것만 고른다.
    Only,
    /// ⌘(Ctrl)로 눌렀다: 그것을 더 고르거나 뺀다.
    Toggle,
    /// Shift로 눌렀다: 마지막으로 누른 항목부터 거기까지 고른다. `add`(⌘도 눌렀다)면 고른 것에 더한다.
    Range { add: bool },
    /// 오른쪽 단추로 누르거나 끌기 시작했다: 고른 것 가운데 하나면 그대로 두고, 아니면 그것만 고른다.
    Keep,
}

/// 타임라인으로 끄는 원본. 소스 모니터에서는 비디오만이나 오디오만 끌 수 있고, 그때는 그 종류의
/// 트랙에만 놓인다(FilmCraft와 같다).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AssetDrag {
    asset: AssetId,
    video: bool,
    audio: bool,
    from_source: bool,
}

/// 저장하지 않은 변경을 물은 뒤 할 일.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Then {
    NewProject,
    OpenProject,
    /// 이 프로젝트 파일을 연다(최근 항목).
    OpenPath(PathBuf),
    /// 이 세션의 복구 사본을 연다(저장 안 된 변경 사항 복구).
    Recover(String),
    /// 이 프로젝트 템플릿으로 새 프로젝트를 만든다.
    FromTemplate(PathBuf),
    Quit,
    /// 설치한 새 버전으로 다시 시작한다.
    Restart,
}

/// 화면 가운데의 질문 창.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Prompt {
    /// 저장하지 않은 변경이 있다.
    Unsaved(Then),
    /// 지우려는 프로젝트 항목을 시퀀스가 쓴다(지우면 그 클립도 빠진다).
    ClearUsed(Vec<AssetId>),
    /// 파일 ▸ 되돌리기: 마지막으로 저장한 뒤의 변경을 버릴지.
    Revert,
}

#[derive(Clone, Copy, Debug)]
enum Answer {
    Save,
    DontSave,
    Cancel,
    ClearAnyway,
    Revert,
}

/// 진행 중인 영상 확인(ffprobe) 작업.
struct Import {
    result: Receiver<Imported>,
    /// 켜면 작업 스레드가 ffprobe를 종료시키고 끝난다.
    cancel: Arc<AtomicBool>,
    thread: JoinHandle<()>,
    /// 그래픽 ▸ 새 레이어 ▸ 파일에서…: 가져오면 재생 헤드에 놓는다.
    place: bool,
    /// 가져온 뒤 알릴 말(내보낸 프레임을 가져올 때).
    announce: Option<String>,
}

/// 가져오기 작업이 검사한 것.
enum Imported {
    Media(Result<MediaInfo, ProbeError>),
    /// 타임라인 문서(파일 ▸ 가져오기…로 고른 XML·FCPXML·OTIO).
    Timeline(Result<timeline_import::TimelineFile, String>),
    /// 클립 ▸ 프록시 ▸ 프록시 연결…로 고른 파일(붙일 항목과 함께).
    Proxy(AssetId, Result<MediaInfo, ProbeError>),
    /// 미디어 브라우저에서 가져온 파일과 폴더.
    Batch(media_browser::Batch),
    /// 창에 끌어 놓은 파일과 폴더, 타임라인에 놓았으면 그 자리.
    Dropped(media_browser::Batch, Option<file_drop::Place>),
    /// 미디어 브라우저에서 소스 모니터로 열려고 가져온 파일.
    OpenInSource(Result<MediaInfo, ProbeError>),
}

/// 새 버전 확인. 결과를 알리면 스레드가 끝난다(저절로 하는 확인은 새 버전을 찾았을 때만 알린다).
struct UpdateCheck {
    result: Receiver<update::UpdateStatus>,
    cancel: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

/// 앱 안 업데이트(알림의 "업데이트").
enum Updating {
    /// 받아 설치하는 중. `progress`는 받은 비율(0–1).
    Running {
        progress: f32,
        events: Receiver<UpdateEvent>,
        cancel: Arc<AtomicBool>,
        thread: JoinHandle<()>,
    },
    /// 설치했다. 다시 시작하면 새 버전이 열린다(다시 시작할 때 꺼내 쓴다).
    Installed(Option<update::Relaunch>),
    /// 설치하지 못했다: 까닭. 알림은 받기 링크를 보인다.
    Failed(String),
}

enum UpdateEvent {
    Progress(f32),
    Done(Result<update::Relaunch, String>),
}

pub struct KatarinaApp {
    services: Services,
    ctx: egui::Context,
    project: Project,
    tools: Result<FfmpegTools, ToolError>,
    /// 인코더 확인 결과(있는 인코더 목록). 아직 확인 중이면 `None`.
    encoders: Option<Result<Encoders, ToolError>>,
    encoder_check: Option<Receiver<Result<Encoders, ToolError>>>,
    player: Option<Player>,
    snapshot: Option<Snapshot>,
    texture: Option<TextureHandle>,
    /// 지금 텍스처에 올라가 있는 프레임.
    shown: Option<Arc<VideoFrame>>,
    importing: Option<Import>,
    export: Option<ExportJob>,
    /// 내보내는 동안의 자막 일(번인 그림 폴더, 따로 쓸 자막 파일).
    export_captions: export_page::CaptionJob,
    /// 내보내기 대기열.
    queue: export_queue::ExportQueue,
    /// 지금 내보내는 작업(바로 내보내기나 대기열)의 속도 기록. 남은 시간을 어림한다.
    export_pace: export_queue::Pace,
    message: Option<Message>,
    timeline: TimelineView,
    /// 타임라인 클립의 썸네일과 파형.
    overview: OverviewCache,
    meters: AudioMeters,
    update_check: Option<UpdateCheck>,
    /// 도움말 ▸ 업데이트 확인…으로 지금 묻는 중.
    manual_update_check: Option<UpdateCheck>,
    /// 받을 수 있는 새 버전의 이름.
    new_version: Option<String>,
    /// 새 버전 알림 카드를 보인다(닫으면 상태 표시줄의 링크만 남는다).
    update_card: bool,
    /// 앱 안 업데이트.
    updating: Option<Updating>,
    mode: Mode,
    layout: dock::Layout,
    tool: Tool,
    /// 프로젝트 패널의 보기(아이콘·목록, 정렬, 검색어).
    project_view: project_panel::ProjectView,
    /// 저장한(또는 연) 프로젝트 파일.
    project_path: Option<PathBuf>,
    /// 프로젝트 패널에서 고른 원본.
    /// 프로젝트 패널에서 고른 항목들(고른 순서). 마지막 것이 대표다: 속성 패널과 항목 하나를 다루는 명령이 쓴다.
    chosen_assets: Vec<AssetId>,
    /// Shift로 범위를 고를 때의 한쪽 끝: 마지막으로 그냥(또는 ⌘로) 누른 항목.
    chosen_anchor: Option<AssetId>,
    /// 프로젝트 패널이나 소스 모니터에서 타임라인으로 끄는 원본.
    asset_drag: Option<AssetDrag>,
    /// 지난 프레임에 파일 탐색기에서 끌어 온 파일이 창 위에 있었다.
    files_hovering: bool,
    /// 복사하거나 잘라 낸 타임라인 클립.
    clipboard: Clipboard,
    /// 효과 컨트롤에서 복사하거나 잘라 낸 키프레임(클립을 복사하면 비고, 이것을 복사하면 클립 쪽이 빈다).
    key_clipboard: katarina_core::keyframe_edit::KeyClipboard,
    /// 소스 모니터에 연 원본.
    source: Option<source::SourceMonitor>,
    source_view: MonitorView,
    program_view: MonitorView,
    prompt: Option<Prompt>,
    /// 트랙 추가·삭제 대화상자.
    track_dialog: Option<tracks_dialog::TrackDialog>,
    /// 시퀀스 설정 대화상자의 입력.
    sequence_dialog: Option<sequence_dialog::SequenceDraft>,
    /// 속도/지속 시간 대화상자의 입력.
    speed_dialog: Option<speed_dialog::SpeedDraft>,
    /// 중첩 시퀀스 이름 대화상자의 입력.
    nest_dialog: Option<String>,
    /// 클립 ▸ 멀티 카메라 소스 시퀀스 만들기… 창.
    create_multicam: Option<multicam::CreateDialog>,
    merge_clips: Option<multicam::MergeDialog>,
    /// 클립 ▸ 동기화… 창.
    sync_dialog: Option<multicam::SyncDialog>,
    /// 파일 ▸ 새로 만들기 ▸ 색상 매트… 창.
    matte_dialog: Option<synthetic::MatteDraft>,
    /// 색상 매트 색상 창(프로젝트 패널에서 색상 매트를 두 번 누름).
    matte_color: Option<synthetic::MatteColor>,
    /// 클립 ▸ 멀티 카메라 ▸ 카메라 편집… 창.
    cameras_dialog: Option<multicam::CamerasDialog>,
    /// 진행 중인 소리로 맞추기.
    audio_sync: Option<multicam::AudioSync>,
    /// 보기 ▸ 멀티 카메라 보기.
    cameras: Option<multicam::CameraView>,
    /// 오디오 게인 대화상자(입력과 잰 피크는 닫아도 남는다).
    gain: gain_dialog::GainState,
    /// 클립 이름 바꾸기 대화상자의 입력.
    rename_dialog: Option<rename_dialog::RenameDraft>,
    /// 편집 ▸ 특성 붙여넣기…·특성 제거… 대화상자의 입력.
    attributes_dialog: Option<attributes_dialog::AttributesDraft>,
    /// 편집 ▸ 찾기… 창의 입력과, 다음 찾기가 이어 가는 마지막 찾기.
    find: Option<find::FindDraft>,
    /// 파일 ▸ 새로 만들기 ▸ 검색 빈… 창.
    search_bin_dialog: Option<find::SearchBinDraft>,
    /// 파일 ▸ 프로젝트 설정 창.
    project_settings: Option<project_settings::Draft>,
    /// 수집 ▸ 복사가 진행 중이면 그 작업.
    ingest_copy: Option<ingest::Copying>,
    /// 파일 ▸ 템플릿으로 저장…·템플릿에서 프로젝트… 창.
    project_template: Option<project_templates::Dialog>,
    /// 창 ▸ 작업 영역 ▸ 새 작업 영역으로 저장…·작업 영역 편집… 창.
    workspace_dialog: Option<workspaces::Dialog>,
    /// 도움말 ▸ Katarina 정보 창(보는 탭).
    about: Option<about::Tab>,
    /// 보기 ▸ 표시 모드 ▸ 비교 보기의 기준 프레임을 읽는 재생기(비교 보기일 때만)와 기준(시퀀스 프레임).
    comparison: Option<comparison::Comparison>,
    /// 프로그램 모니터에서 재생 중인 프리셋 미리보기.
    preset_play: Option<preset_play::PresetPlay>,
    shorts: shorts::Shorts,
    compare_ref: Option<i64>,
    /// 프로그램 모니터 전체 화면.
    cinema: Option<cinema::Cinema>,
    last_find: Option<find::LastFind>,
    /// 재생 헤드 따라 선택이 마지막으로 고른 재생 헤드 자리.
    followed_at: Option<SeqFrame>,
    /// 열린 시퀀스 단순화 창.
    simplify: Option<katarina_core::simplify::Simplify>,
    /// 열린 프레임 고정 옵션 창.
    frame_hold: Option<frame_hold_dialog::FrameHoldDraft>,
    automate: Option<automate_dialog::AutomateDraft>,
    /// 보기 ▸ 안내선 추가…·안내선 템플릿 창.
    guide_dialog: Option<guide_dialog::GuideDialog>,
    /// 클립 ▸ 수정 ▸ 타임코드… 창.
    timecode_draft: Option<timecode_dialog::TimecodeDraft>,
    /// 열린 푸티지 해석 창.
    interpret_draft: Option<interpret_dialog::InterpretDraft>,
    subclip_draft: Option<subclip_dialog::SubclipDraft>,
    scene_draft: Option<scene_dialog::SceneDraft>,
    scene_job: Option<scene_dialog::SceneJob>,
    /// AI 메뉴(받아쓰기, AI 설정…)와 텍스트 패널의 대본 탭.
    ai: ai_menu::AiState,
    /// 파일 ▸ 내보내기 ▸ 유튜브의 창, 로그인, 올리기.
    youtube: youtube_upload::YoutubeState,
    /// 파일 ▸ 미디어 연결… 창과 그 후보를 견주는 일.
    link_draft: Option<link_media::LinkDraft>,
    link_job: Option<link_media::LinkJob>,
    normalize_mix: normalize_mix::NormalizeMix,
    /// 클립 ▸ 프록시.
    proxies: proxies::Proxies,
    /// 렌더 파일과 렌더 막대.
    render_files: render_files::RenderFiles,
    media_browser: media_browser::MediaBrowser,
    /// 파일 ▸ 프로젝트 관리자….
    project_manager: project_manager::ProjectManager,
    /// 파일 ▸ 내보내기 ▸ OMF…·AAF….
    interchange_export: interchange_export::InterchangeExport,
    /// 클립 ▸ 리믹스의 분석 작업, 속성 창, 기억한 분석.
    remix: remix::RemixState,
    /// 파일 ▸ 오프라인으로 만들기… 창.
    offline_draft: Option<link_media::OfflineDraft>,
    /// 고른 편집점(트림 편집). 있으면 프로그램 모니터가 트림 모니터다.
    edit_points: Vec<katarina_core::EditPoint>,
    /// 트림 모니터의 움직인 프레임 수(나가는 쪽 끝, 들어오는 쪽 시작): 편집점을 고른 뒤로.
    trim_shift: (i64, i64),
    trim_view: trim_monitor::TrimView,
    /// 클립 ▸ 비디오 옵션 ▸ 필드 옵션… 창(고른 클립들에 쓸 값).
    field_options: Option<katarina_core::FieldOptions>,
    /// 열려 있는 도움말 ▸ 시스템 호환성 보고서의 줄들.
    report: Option<Vec<String>>,
    /// 클립 수정: 오디오 채널 대화상자의 입력.
    channels_dialog: Option<audio_channels_dialog::ChannelsDraft>,
    /// 오디오 트랙 믹서 패널의 보기 상태.
    mixer: mixer::MixerUi,
    /// 기본 사운드 패널의 화면 상태, 사용자 사운드 사전 설정, 진행 중인 분석.
    sound: essential_sound::SoundUi,
    /// 보이스오버 녹음(설정 창, 녹음 중이거나 저장 중인 테이크).
    voice_over: voice_over::VoiceOver,
    /// 진행 중인 오디오 추출.
    extracting: Option<extract_audio::Extraction>,
    /// 그래픽 ▸ 프로젝트 글꼴 바꾸기… 대화상자.
    fonts_dialog: Option<fonts_dialog::FontsDialog>,
    /// 프레임 내보내기 대화상자.
    frame_dialog: Option<frame_export::FrameDialog>,
    /// 이번 프레임의 포인터 자리(커서 아래 패널 최대화).
    pointer: Option<Pos2>,
    /// 이번 실행에서 마지막으로 프레임을 내보낸 폴더.
    frame_folder: Option<PathBuf>,
    /// 파일 ▸ 내보내기 ▸ 자막… 대화상자와 지난번에 고른 형식.
    caption_dialog: Option<file_export::CaptionDialog>,
    caption_format: export_page::SidecarFormat,
    /// 그래픽 템플릿 라이브러리와 찾아보기·내보내기 상태.
    templates: templates::Templates,
    /// 타임라인이 지금 그리는 시퀀스와, 시퀀스마다 기억한 확대·스크롤(탭을 오갈 때 되살린다).
    timeline_sequence: Option<AssetId>,
    timeline_views: HashMap<AssetId, crate::timeline::SavedView>,
    /// 전환 지속 시간 설정 대화상자.
    duration_dialog: Option<transition_dialog::DurationDialog>,
    /// 효과 패널에서 끄는 전환.
    transition_drag: Option<TransitionKind>,
    /// 효과 패널에서 끄는 효과.
    fx_drag: Option<katarina_core::FxKind>,
    /// 효과 패널에서 끄는 효과 사전 설정.
    preset_drag: Option<Box<katarina_core::EffectPreset>>,
    /// 효과 사전 설정(내장과 사용자).
    effect_presets: crate::effect_presets::EffectPresetLibrary,
    /// 사전 설정 저장 대화상자와 가져오기 결과.
    preset_dialogs: preset_dialogs::PresetDialogs,
    /// 효과 패널의 검색어.
    effects_search: String,
    /// 효과 사전 설정 패널(고른 폴더, 그림 크기, 미리보기).
    presets_panel: presets_panel::PresetsPanel,
    /// 그래픽 클립 편집(고른 레이어, 모니터에서 고치는 글자).
    graphics: graphics::GraphicsUi,
    /// 비디오 스코프의 설정과 그린 그림.
    scopes: crate::scopes::ScopesState,
    scope_textures: scopes_panel::ScopeTextures,
    /// 효과 컨트롤에서 끌기를 막 시작했다(다음 변경은 새 작업 내역 단계).
    effects_drag_started: bool,
    /// 모션을 고른 클립: 프로그램 모니터에 모션 상자를 그린다.
    motion_box: Option<ClipId>,
    /// 지난 프레임에 고른 클립들: 바뀌면 새로 고른 클립에 모션 상자를 그린다.
    boxed_selection: Vec<ClipId>,
    /// 고른 불투명도 마스크와 마스크 펜(프로그램 모니터에서 고친다).
    masks: mask_overlay::MaskUi,
    /// 텍스트 패널에서 고치는 중인 자막과 그 글.
    caption_edit: Option<(CaptionId, String)>,
    /// 텍스트 패널에서 입력란으로 갈 자막(타임라인에서 두 번 누름).
    focus_caption: Option<CaptionId>,
    /// 마커 편집 대화상자.
    marker_dialog: Option<marker_dialog::MarkerDraft>,
    /// 플래시 큐 마커 대화상자의 이름과 설명.
    flash_cue_dialog: Option<(String, String)>,
    /// 마커 패널의 보기 상태(숨긴 색 포함).
    markers_panel: markers_panel::MarkersPanel,
    /// 저장할지 물은 뒤 창을 닫는 중이다.
    closing: bool,
    /// 설정(최근 프로젝트, 자동 저장).
    prefs: Prefs,
    /// 자동 저장과 복구 사본(설정 파일이 없으면 끈다: 테스트).
    persistence: Option<crate::autosave::Persistence>,
    /// 저장 안 된 변경 사항 복구 대화상자에서 고른 세션(열려 있을 때).
    recovery: Option<usize>,
    /// 설정 창.
    preferences: Option<preferences::PrefsDraft>,
    /// 지금 egui 스타일에 적용한 모양(설정 ▸ 모양, 도구 설명). 바뀌면 스타일을 다시 만든다.
    look: Option<preferences::Look>,
    /// 지금 적용한 (설정 ▸ 모양 ▸ UI 배율, 화면의 배율).
    ui_scale: Option<(Option<f32>, Option<f32>)>,
    /// 편집 ▸ 키보드 단축키 창(열려 있으면).
    shortcut_editor: Option<shortcuts_dialog::Editor>,
    /// 명령마다의 단축키(설정 파일에 남는다).
    keymap: crate::keymap::Keymap,
    /// 내보내기 화면의 입력.
    export_form: export_page::ExportForm,
    /// 내장·사용자 내보내기 사전 설정과 즐겨찾기.
    presets: crate::export_presets::PresetLibrary,
    /// 사전 설정 관리자 창.
    preset_manager: Option<preset_manager::PresetManager>,
    /// 빠른 내보내기 창.
    quick: Option<quick_export::QuickExport>,
    /// 이번 실행에서 빠른 내보내기에 마지막으로 쓴 사전 설정.
    quick_preset: Option<String>,
    #[cfg(target_os = "macos")]
    native_menu: Option<crate::native_menu::NativeMenu>,
}

impl KatarinaApp {
    pub fn new(cc: &eframe::CreationContext<'_>, services: Services) -> Self {
        theme::apply(&cc.egui_ctx);
        // 시스템 글꼴 목록을 미리 찾아 둔다(글꼴을 처음 고를 때 기다리지 않게).
        thread::spawn(katarina_text::fonts::scan_system_fonts);
        // 클립을 분석하는 효과(워프 안정기 등)가 분석을 시작하거나 끝내면 상태 표시줄을 다시 그린다.
        let ctx = cc.egui_ctx.clone();
        katarina_media::analysis::on_change(move || ctx.request_repaint());
        let update_check = {
            let (tx, rx) = mpsc::channel();
            let cancel = Arc::new(AtomicBool::new(false));
            let (check, interval) = (services.check_update, services.update_interval);
            let (worker_cancel, ctx) = (cancel.clone(), cc.egui_ctx.clone());
            let thread = thread::spawn(move || {
                // 시작할 때 묻고, 새 버전이 없으면 작업하는 동안 간격마다 다시 묻는다.
                loop {
                    if let found @ update::UpdateStatus::Newer(_) = check(&worker_cancel) {
                        let _ = tx.send(found);
                        ctx.request_repaint();
                        return;
                    }
                    let deadline = std::time::Instant::now() + interval;
                    loop {
                        if worker_cancel.load(Ordering::Acquire) {
                            return;
                        }
                        let left = deadline.saturating_duration_since(std::time::Instant::now());
                        if left.is_zero() {
                            break;
                        }
                        // 앱을 닫을 때 깨운다.
                        thread::park_timeout(left);
                    }
                }
            });
            UpdateCheck {
                result: rx,
                cancel,
                thread,
            }
        };
        #[cfg(target_os = "macos")]
        let native_menu = services
            .native_menu
            .then(|| crate::native_menu::NativeMenu::install(cc.egui_ctx.clone()));
        let prefs = services.preferences.as_deref().map(Prefs::load).unwrap_or_default();
        let keymap = crate::keymap::Keymap::from_prefs(&prefs.shortcuts);
        // 자동 저장과 복구 사본은 설정 파일이 있는 앱 데이터 폴더에 둔다.
        let started = services.preferences.as_deref().and_then(Path::parent).map(|folder| {
            let ctx = cc.egui_ctx.clone();
            crate::autosave::Persistence::start(
                &crate::autosave::AutosaveConfig::new(folder),
                prefs.auto_save.clone(),
                move || ctx.request_repaint(),
            )
        });
        let (persistence, persistence_error) = match started {
            Some(Ok(p)) => (Some(p), None),
            Some(Err(error)) => {
                log::warn!("auto-save and crash recovery unavailable: {error}");
                (None, Some(error))
            }
            None => (None, None),
        };
        // 끝난 세션이 남긴 저장하지 않은 변경은 시작하자마자 묻는다.
        let recovery = persistence
            .as_ref()
            .is_some_and(|p| !p.candidates.is_empty())
            .then_some(0);
        let export_form = export_page::ExportForm::new(services.export.clone());
        // 사용자 사전 설정은 설정 파일 옆에 둔다.
        let presets = crate::export_presets::PresetLibrary::load(
            services
                .preferences
                .as_deref()
                .and_then(Path::parent)
                .map(|folder| folder.join(crate::export_presets::FILE_NAME)),
        );
        // 사용자 효과 사전 설정도 설정 파일 옆에 둔다.
        let effect_presets = crate::effect_presets::EffectPresetLibrary::load(
            services
                .preferences
                .as_deref()
                .and_then(Path::parent)
                .map(|folder| folder.join(crate::effect_presets::FILE_NAME)),
        );
        // 사용자 사운드 사전 설정도 설정 파일 옆에 둔다.
        let sound = essential_sound::SoundUi::new(
            services
                .preferences
                .as_deref()
                .and_then(Path::parent)
                .map(|folder| folder.join(essential_sound::PRESETS_FILE)),
        );
        let mut app = Self {
            services,
            ctx: cc.egui_ctx.clone(),
            project: Project::new(),
            tools: Err(ToolError::NotFound { tool: "ffmpeg" }),
            encoders: None,
            encoder_check: None,
            player: None,
            snapshot: None,
            texture: None,
            shown: None,
            importing: None,
            export: None,
            export_captions: Default::default(),
            queue: Default::default(),
            export_pace: Default::default(),
            message: None,
            timeline: TimelineView::default(),
            overview: OverviewCache::new(cc.egui_ctx.clone()),
            meters: AudioMeters::new(prefs.meters),
            update_check: Some(update_check),
            manual_update_check: None,
            new_version: None,
            update_card: false,
            updating: None,
            mode: Mode::Edit,
            layout: dock::Layout::default(),
            tool: Tool::Selection,
            project_view: project_panel::ProjectView::default(),
            project_path: None,
            chosen_assets: Vec::new(),
            chosen_anchor: None,
            asset_drag: None,
            files_hovering: false,
            clipboard: Clipboard::default(),
            key_clipboard: Default::default(),
            source: None,
            source_view: MonitorView::new(MonitorKind::Source),
            program_view: MonitorView::new(MonitorKind::Program),
            prompt: None,
            track_dialog: None,
            sequence_dialog: None,
            speed_dialog: None,
            nest_dialog: None,
            create_multicam: None,
            merge_clips: None,
            sync_dialog: None,
            matte_dialog: None,
            matte_color: None,
            cameras_dialog: None,
            audio_sync: None,
            cameras: None,
            gain: Default::default(),
            rename_dialog: None,
            attributes_dialog: None,
            find: None,
            search_bin_dialog: None,
            project_settings: None,
            ingest_copy: None,
            project_template: None,
            workspace_dialog: None,
            about: None,
            comparison: None,
            preset_play: None,
            shorts: shorts::Shorts::default(),
            compare_ref: None,
            cinema: None,
            last_find: None,
            followed_at: None,
            simplify: None,
            frame_hold: None,
            report: None,
            automate: None,
            guide_dialog: None,
            timecode_draft: None,
            interpret_draft: None,
            subclip_draft: None,
            scene_draft: None,
            scene_job: None,
            ai: Default::default(),
            youtube: Default::default(),
            link_draft: None,
            link_job: None,
            normalize_mix: Default::default(),
            proxies: Default::default(),
            render_files: Default::default(),
            media_browser: Default::default(),
            project_manager: Default::default(),
            interchange_export: Default::default(),
            remix: Default::default(),
            offline_draft: None,
            edit_points: Vec::new(),
            trim_shift: (0, 0),
            trim_view: trim_monitor::TrimView::default(),
            field_options: None,
            channels_dialog: None,
            mixer: Default::default(),
            sound,
            voice_over: Default::default(),
            extracting: None,
            fonts_dialog: None,
            frame_dialog: None,
            pointer: None,
            frame_folder: None,
            caption_dialog: None,
            caption_format: Default::default(),
            templates: templates::Templates::default(),
            timeline_sequence: None,
            timeline_views: HashMap::new(),
            duration_dialog: None,
            transition_drag: None,
            fx_drag: None,
            preset_drag: None,
            effect_presets,
            preset_dialogs: Default::default(),
            effects_search: String::new(),
            presets_panel: presets_panel::PresetsPanel::new(cc.egui_ctx.clone()),
            effects_drag_started: false,
            graphics: graphics::GraphicsUi::default(),
            scopes: crate::scopes::ScopesState::default(),
            scope_textures: Vec::new(),
            motion_box: None,
            boxed_selection: Vec::new(),
            masks: Default::default(),
            caption_edit: None,
            focus_caption: None,
            marker_dialog: None,
            flash_cue_dialog: None,
            markers_panel: Default::default(),
            closing: false,
            prefs,
            persistence,
            recovery,
            preferences: None,
            look: None,
            ui_scale: None,
            shortcut_editor: None,
            keymap,
            export_form,
            presets,
            preset_manager: None,
            quick: None,
            quick_preset: None,
            #[cfg(target_os = "macos")]
            native_menu,
        };
        app.find_tools();
        app.apply_settings(&cc.egui_ctx);
        app.apply_media_cache();
        // 저장한 작업 영역과 지난번 작업 영역.
        app.load_workspaces();
        // 설정 ▸ 일반 ▸ 시작 시 ▸ 최근 항목 열기: 있는 것 가운데 가장 최근 프로젝트를 연다(복구할 것이 있으면 그것을
        // 먼저 묻는다).
        if app.prefs.settings.general.at_startup == "openMostRecent"
            && app.recovery.is_none()
            && let Some(path) = app.prefs.recent_projects.iter().find(|p| p.exists()).cloned()
        {
            app.open_project(path);
        }
        // 자동 저장이 켜져 있어도 쓸 곳을 만들지 못했다: 모르고 지나가지 않게 알린다.
        if let Some(error) = persistence_error {
            app.say(
                MessageKind::Error,
                tf!(
                    "자동 저장과 충돌 복구를 쓸 수 없습니다({error}). 파일 ▸ 저장으로 자주 저장하세요.",
                    error
                ),
            );
        }
        app
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    /// 프로그램 모니터에서 시퀀스 화면을 그린 사각형.
    /// 프로그램 모니터에서 그래픽 글자를 고치는 중인지.
    pub fn editing_graphic_text(&self) -> bool {
        self.graphics.editing()
    }

    /// 고른 그래픽 레이어들.
    pub fn selected_graphic_layers(&self) -> Vec<usize> {
        self.graphics.layers.clone()
    }

    pub fn program_picture(&self) -> Option<Rect> {
        self.program_view.picture_rect()
    }

    /// 프로그램 모니터의 보기 상태(재생 해상도, 확대, 세이프 마진).
    /// 고른 편집점(트림 편집).
    pub fn edit_points(&self) -> &[katarina_core::EditPoint] {
        &self.edit_points
    }

    pub fn program_monitor(&self) -> &MonitorView {
        &self.program_view
    }

    /// 프로그램 모니터에 모션 상자가 그려지는 클립.
    pub fn motion_box(&self) -> Option<ClipId> {
        self.motion_target().and(self.motion_box)
    }

    /// 고른 불투명도 마스크(클립, 번호).
    pub fn selected_mask(&self) -> Option<(ClipId, u64)> {
        self.masks.selected
    }

    /// 마스크 펜이 켜진 클립과 지금까지 찍은 점 수.
    pub fn mask_pen(&self) -> Option<(ClipId, usize)> {
        self.masks.pen_clip().map(|c| (c, self.masks.pen_points()))
    }

    /// 이번 프레임에 읽은 플레이어 상태.
    pub fn player_snapshot(&self) -> Option<&Snapshot> {
        self.snapshot.as_ref()
    }

    /// 화면에 보이는 프레임(재생 중이면 플레이어가 낸 프레임)의 자막들(C1부터).
    fn shown_captions(&self) -> Vec<(String, katarina_core::CaptionStyle)> {
        let shown = self
            .snapshot
            .as_ref()
            .and_then(|s| s.frame.as_ref())
            .map_or(self.project.playhead(), |f| f.seq_frame);
        self.project
            .sequence()
            .map(|s| {
                s.styled_captions_at(shown)
                    .into_iter()
                    .map(|(c, style)| (c.text.clone(), style.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn message(&self) -> Option<&Message> {
        self.message.as_ref()
    }

    /// 오디오 미터의 채널별 (레벨, 최고점) dB.
    pub fn meter_levels(&self) -> [[f32; 2]; 2] {
        self.meters.levels()
    }

    /// 오디오 미터의 표시(설정 파일에 남는 값).
    pub fn meter_prefs(&self) -> crate::prefs::MeterPrefs {
        self.prefs.meters
    }

    /// 오디오 미터의 음량: (순간, 단기, 통합 LUFS, 트루 피크 dBTP).
    pub fn loudness(&self) -> [f64; 4] {
        self.meters.loudness()
    }

    /// 소스 모니터에 연 원본과 그 위치(원본 프레임 격자).
    pub fn source_monitor(&self) -> Option<(AssetId, i64)> {
        self.source.as_ref().map(|s| (s.asset, s.position()))
    }

    /// 타임라인 썸네일·파형을 만들고 있는지.
    pub fn is_drawing_overviews(&self) -> bool {
        self.overview.is_busy()
    }

    pub fn is_exporting(&self) -> bool {
        self.export.is_some()
    }

    pub fn is_importing(&self) -> bool {
        self.importing.is_some()
    }

    /// 비디오 스코프의 설정.
    pub fn scopes(&self) -> &crate::scopes::ScopesState {
        &self.scopes
    }

    /// 지금 작업 영역.
    pub fn workspace(&self) -> dock::WorkspaceId {
        self.layout.workspace().clone()
    }

    pub fn timeline(&self) -> &TimelineView {
        &self.timeline
    }

    /// 저장한(또는 연) 프로젝트 파일.
    pub fn project_path(&self) -> Option<&Path> {
        self.project_path.as_deref()
    }

    /// 질문 창이 떠 있는지.
    pub fn is_asking(&self) -> bool {
        self.prompt.is_some()
    }

    /// 상단 바의 프로젝트 이름. 저장하지 않은 변경이 있으면 "- 편집됨"을 붙인다.
    pub fn title(&self) -> String {
        let name = self
            .project_path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map_or_else(|| t!("제목 없음").to_string(), |s| s.to_string_lossy().into_owned());
        if self.project.is_dirty() {
            tf!("{name} - 편집됨", name)
        } else {
            name
        }
    }

    /// 프로젝트 패널에서 고른 원본, 없으면 하나뿐인 원본(속성 패널에 보인다).
    /// 프로젝트 패널에서 고른 항목(원본이나 시퀀스).
    fn chosen_item(&self) -> Option<AssetId> {
        self.chosen_primary()
            .filter(|id| self.project.asset(*id).is_some())
            .or(self.chosen_asset().map(|a| a.id))
    }

    fn chosen_asset(&self) -> Option<&MediaAsset> {
        let assets = self.project.assets();
        self.chosen_primary()
            .and_then(|id| assets.iter().find(|a| a.id == id))
            .or(if assets.len() == 1 { assets.first() } else { None })
    }

    /// 프로젝트 패널에서 고른 항목들 가운데 대표(마지막에 고른 것).
    fn chosen_primary(&self) -> Option<AssetId> {
        self.chosen_assets.last().copied()
    }

    /// 프로젝트 패널에서 고른 항목들(원본이나 시퀀스, 고른 순서). 고른 것이 없으면 [`Self::chosen_item`].
    fn chosen_items(&self) -> Vec<AssetId> {
        let chosen: Vec<AssetId> = self
            .chosen_assets
            .iter()
            .copied()
            .filter(|id| self.project.asset(*id).is_some())
            .collect();
        if chosen.is_empty() {
            self.chosen_item().into_iter().collect()
        } else {
            chosen
        }
    }

    /// 프로젝트 패널에서 `item`만 고른다(`None`이면 아무것도 고르지 않는다).
    fn choose(&mut self, item: Option<AssetId>) {
        self.chosen_assets = item.into_iter().collect();
        self.chosen_anchor = item;
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn tool(&self) -> Tool {
        self.tool
    }

    /// 편집 화면에 열려 있는 패널들(떠 있는 패널 포함).
    pub fn panels(&self) -> Vec<Panel> {
        self.layout.panels()
    }

    /// 도킹을 해제해 자기 창에 떠 있는 패널들.
    pub fn floating_panels(&self) -> Vec<Panel> {
        self.layout.floating()
    }

    /// 포커스를 가진 패널.
    pub fn focused_panel(&self) -> Option<Panel> {
        self.layout.focused()
    }

    /// 패널과 같은 묶음에 있는 패널들.
    pub fn panel_group(&self, panel: Panel) -> Vec<Panel> {
        self.layout.group(panel)
    }

    /// 패널이 든 묶음이 마지막으로 그려진 자리.
    pub fn panel_rect(&self, panel: Panel) -> Option<Rect> {
        self.layout.rect(panel)
    }

    /// 상단 바가 제목 표시줄 자리에 있고 메뉴는 시스템 메뉴 막대에 있는지.
    fn integrated_titlebar(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            self.native_menu.is_some()
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }

    /// FFmpeg를 찾고, 찾았으면 플레이어를 띄우고 인코더를 확인한다.
    fn find_tools(&mut self) {
        self.tools = FfmpegTools::locate();
        self.overview.set_tools(self.tools.clone().ok());
        self.encoders = None;
        self.encoder_check = None;
        self.player = None;
        let Ok(tools) = self.tools.clone() else { return };

        let ctx = self.ctx.clone();
        let player = Player::new(tools.clone(), self.services.audio.clone(), move || {
            ctx.request_repaint()
        });
        set_resolutions(&player, &self.program_view);
        player.set_proxies(self.prefs.proxies);
        player.set_return_to_start(self.prefs.settings.timeline.return_to_beginning);
        player.set_plan(self.program_plan(), self.project.playhead());
        self.player = Some(player);

        // ffmpeg를 한 번 실행하므로 UI 스레드 밖에서 한다.
        let (tx, rx) = mpsc::channel();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(tools.check_encoders());
            ctx.request_repaint();
        });
        self.encoder_check = Some(rx);
    }

    fn can_export(&self) -> bool {
        self.project.can_export()
            && self.export.is_none()
            && !self.queue.busy()
            && self.tools.is_ok()
            && matches!(self.encoders, Some(Ok(_)))
    }

    /// 지금 내보내는 작업(바로 내보내기, 없으면 대기열의 인코딩 중인 항목)의 진행률.
    fn export_progress(&self) -> Option<f32> {
        match self.export.as_ref().map(ExportJob::status) {
            Some(ExportStatus::Running { progress }) => Some(progress),
            _ => self.queue.progress(),
        }
    }

    fn can_import(&self) -> bool {
        self.tools.is_ok() && self.importing.is_none()
    }

    fn playing(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|s| s.playing)
    }

    /// 메뉴 항목을 지금 쓸 수 있는지.
    fn enabled(&self, command: Command) -> bool {
        if let Some(on) = self.multicam_enabled(command).or_else(|| self.ai_enabled(command)) {
            return on;
        }
        let has_sequence = self.project.duration() > 0;
        let target = || graphics::target_graphic(self);
        let chosen = || target().map_or(0, |c| graphics::selected_layers(self, c.id).len());
        match command {
            Command::NewLayer(_) => self.project.sequence().is_some(),
            Command::AlignFrame(_)
            | Command::Arrange(_)
            | Command::SelectLayer(_)
            | Command::ResetGraphic
            | Command::ResetGraphicDuration => {
                target().is_some_and(|c| c.graphic.as_ref().is_some_and(|g| !g.layers.is_empty()))
            }
            Command::AlignSelection(_) | Command::AlignGroup(_) => chosen() >= 2,
            Command::UpgradeToSourceGraphic => target().is_some(),
            Command::ExportTemplate(_) => {
                target().is_some_and(|c| c.graphic.as_ref().is_some_and(|g| !g.layers.is_empty()))
            }
            Command::UpgradeCaptions => self
                .project
                .sequence()
                .is_some_and(|s| s.caption_tracks().iter().any(|t| !t.captions().is_empty())),
            Command::Distribute(_) => chosen() >= 3,
            Command::SelectGraphic(_) => self
                .project
                .sequence()
                .is_some_and(|s| s.clips().any(|c| c.graphic.is_some())),
            Command::Import | Command::ImportImageSequence => self.can_import(),
            Command::ImportFromMediaBrowser => self.can_import_from_browser(),
            Command::ClearRecent => !self.prefs.recent_projects.is_empty(),
            Command::RecoverUnsaved => self.has_recovery(),
            Command::LinkMedia => self.project.assets().iter().any(|a| a.has_file()),
            Command::MakeOffline => !self.make_offline_targets().is_empty(),
            Command::Revert => self.project_path.is_some() && self.project.is_dirty(),
            Command::SaveCopy | Command::SaveAll => true,
            Command::Close => self.project.sequence().is_some(),
            Command::CloseAllOtherProjects => false,
            Command::SaveAsTemplate | Command::NewFromTemplate => self.can_use_project_templates(),
            Command::UserWorkspace(n) => n < self.layout.user_workspaces().len(),
            Command::NewBinFromSelection => !self.chosen_project_items().is_empty(),
            Command::SequenceFromClip => self.chosen_items().iter().any(|id| self.is_clip_item(*id)),
            Command::OpenRecent(n) => n < self.prefs.recent_projects.len(),
            Command::Undo => self.project.can_undo(),
            Command::Redo => self.project.can_redo(),
            Command::Clear if self.project_panel_clears() => !self.project_items_to_clear().is_empty(),
            Command::SelectAll if self.project_panel_clears() => !self.shown_item_ids().is_empty(),
            Command::DeselectAll if self.project_panel_clears() => !self.chosen_assets.is_empty(),
            Command::Cut | Command::Copy | Command::Clear if !self.focused_keys().is_empty() => true,
            Command::Paste if self.can_paste_keys() => true,
            Command::Clear | Command::RippleDelete => {
                self.project.can_delete()
                    || self.project.can_close_gap()
                    || !self.project.selected_transitions().is_empty()
                    || !self.project.selected_captions().is_empty()
            }
            // 입력란에 커서가 있으면 그 입력란의 글자를 자르고 복사하고 붙여 넣는다.
            Command::Cut => self.ctx.text_edit_focused() || self.project.can_delete(),
            Command::Copy => self.ctx.text_edit_focused() || !self.project.selection().is_empty(),
            Command::Paste | Command::PasteInsert => {
                self.ctx.text_edit_focused() || (!self.clipboard.is_empty() && self.project.sequence().is_some())
            }
            Command::SelectAll => {
                self.ctx.text_edit_focused() || self.project.sequence().is_some_and(|s| s.clips().next().is_some())
            }
            Command::DeselectAll => {
                !self.project.selection().is_empty()
                    || self.project.gap().is_some()
                    || !self.project.selected_transitions().is_empty()
                    || !self.project.selected_captions().is_empty()
            }
            Command::Enable => self.project.can_delete(),
            // 소스 모니터에 포커스가 있으면 소스 마커에, 아니면 시퀀스 마커에 쓴다(FilmCraft와 같다).
            Command::AddMarker => match self.source_marker_owner() {
                Some(owner) => self.project.markers_of(owner).is_some(),
                None => has_sequence,
            },
            Command::GoToNextMarker => self.next_marker(true).is_some(),
            Command::GoToPreviousMarker => self.next_marker(false).is_some(),
            Command::ClearMarker => self.marker_at_playhead(),
            Command::ClearMarkers => match self.source_marker_owner() {
                Some(owner) => self.project.markers_of(owner).is_some_and(|m| !m.is_empty()),
                None => self.project.sequence().is_some_and(|s| !s.markers().is_empty()),
            },
            Command::AddRangeMarker
            | Command::AddChapterMarker
            | Command::AddFlashCueMarker
            | Command::ExportMarkersCsv => self.project.sequence().is_some(),
            Command::AddRangeMarkerInOut => {
                let marks = self.project.sequence_marks();
                marks.mark_in.is_some() && marks.mark_out.is_some()
            }
            Command::ShowAllMarkerColors => self.markers_panel.hides_colors(),
            Command::MarkSelection => !self.project.selection().is_empty(),
            Command::Link => self.link_change().is_some(),
            Command::SpeedDuration => self.selected_clips().iter().any(|c| c.pace.hold.is_none()),
            Command::EnableRemix => self.can_enable_remix(),
            Command::RemixProperties | Command::RevertRemix => self.can_edit_remix(),
            Command::SceneEditDetection => !self.scene_clips().is_empty(),
            Command::AudioGain => !self.project.selection().is_empty(),
            Command::EditOriginal => !self.original_files().is_empty(),
            Command::RippleDeleteHead | Command::SelectAllMatching | Command::RemoveAttributes => {
                !self.project.selection().is_empty()
            }
            Command::PasteAttributes => self.can_paste_attributes(),
            Command::Group | Command::ApplyDefaultTransitions | Command::RevealInProject => {
                !self.project.selection().is_empty()
            }
            Command::ReverseMatchFrame => self.source.is_some() && self.project.sequence().is_some(),
            Command::SimplifySequence => self.project.sequence().is_some(),
            Command::FrameHoldOptions => self.can_frame_hold_options(),
            Command::AutomateToSequence => self.can_automate(),
            Command::DisplayMode(crate::monitor::DisplayMode::Comparison) | Command::SetComparisonReference => {
                self.project.sequence().is_some()
            }
            Command::FullScreenProgram => self.cinema.is_some() || self.project.sequence().is_some(),
            Command::ShowThroughEdits
            | Command::SelectionFollowsPlayhead
            | Command::ToggleProxies
            | Command::PlaybackResolution(_)
            | Command::PausedResolution(_)
            | Command::HighQualityPlayback
            | Command::DisplayMode(_)
            | Command::Magnification(_)
            | Command::SafeMargins
            | Command::ShowRulers
            | Command::ShowGuides
            | Command::LockGuides
            | Command::AddGuide
            | Command::ManageGuides => true,
            Command::ClearGuides | Command::SaveGuidesAsTemplate => !self.viewed_monitor().1.guides().list.is_empty(),
            Command::JoinThroughEdits => self.project.sequence().is_some_and(|s| {
                let selection = self.project.selection();
                s.through_edits().iter().any(|e| {
                    s.track(e.track).is_some_and(|t| !t.locked)
                        && (selection.contains(&e.left) || selection.contains(&e.right))
                })
            }),
            Command::ReplaceFromSource | Command::ReplaceFromSourceMatchFrame => {
                self.source.is_some() && !self.project.selection().is_empty()
            }
            Command::ReplaceFromBin => self.replacement_from_bin().is_some() && !self.project.selection().is_empty(),
            Command::Ungroup => self.selected_clips().iter().any(|c| c.group.is_some()),
            Command::Find => true,
            Command::FindNext => self.can_find_next(),
            Command::Duplicate => !self.duplicate_targets().is_empty(),
            Command::Label(_) | Command::SelectLabelGroup => {
                let (items, clips) = self.label_targets();
                !items.is_empty() || !clips.is_empty()
            }
            Command::RemoveUnused | Command::ConsolidateDuplicates => {
                !self.project.assets().is_empty() || !self.project.synthetic_items().is_empty()
            }
            Command::ExtractAudio => {
                self.tools.is_ok() && self.extracting.is_none() && !self.extract_targets().is_empty()
            }
            Command::RenameClip => self.rename_target().is_some(),
            Command::AudioChannels => self.channels_target().is_some(),
            Command::ModifyTimecode => self.timecode_target().is_some(),
            Command::InterpretFootage => !self.interpret_targets().is_empty(),
            Command::MakeSubclip => self.subclip_source(None).is_some(),
            Command::EditSubclip => self.subclip_target().is_some(),
            Command::BreakoutToMono => self.breakout_target().is_some(),
            Command::Nest => has_sequence && !self.project.selection().is_empty(),
            Command::RevealNested => self.project.nested_clip().is_some(),
            Command::AddFrameHold | Command::InsertFrameHoldSegment => !self.video_clips_at_playhead().is_empty(),
            Command::FieldOptions | Command::ScaleToFrameSize | Command::FitToFrame | Command::FillFrame => {
                !self.selected_video_clips().is_empty()
            }
            Command::TimeInterpolation(_) => !self.selected_movie_clips().is_empty(),
            Command::MatchFrame => self.clip_at_playhead().is_some(),
            Command::Insert | Command::Overwrite => self.source.is_some() && self.project.sequence().is_some(),
            Command::Lift | Command::Extract | Command::MarkClip => has_sequence,
            Command::AddTracks | Command::DeleteTracks | Command::SequenceSettings | Command::AddSubmix => {
                self.project.sequence().is_some()
            }
            Command::NormalizeMix => self.can_normalize_mix(),
            Command::CreateProxies => self.can_create_proxies(),
            Command::ProjectManager => self.can_manage_project(),
            Command::AttachProxy => self.can_attach_proxy(),
            Command::DetachProxies => self.can_detach_proxies(),
            Command::RenderEffectsInToOut => self.can_render(render_files::RenderMode::EffectsInToOut),
            Command::RenderInToOut => self.can_render(render_files::RenderMode::InToOut),
            Command::RenderSelection => self.can_render(render_files::RenderMode::Selection),
            Command::DeleteRenderFiles => self.can_delete_render_files(false),
            Command::DeleteRenderFilesInToOut => self.can_delete_render_files(true),
            Command::MakeSubsequence => self
                .project
                .sequence()
                .is_some_and(|s| !self.project.selection().is_empty() || !s.marks().is_empty()),
            Command::TrimEdit | Command::TrimToPlayhead(..) | Command::ExtendEdit(_) => has_sequence,
            Command::ToggleTrimType
            | Command::TrimBackward
            | Command::TrimForward
            | Command::TrimBackwardMany
            | Command::TrimForwardMany
            | Command::ExtendSelectedEdit => !self.edit_points.is_empty(),
            Command::ApplyVideoTransition | Command::ApplyAudioTransition => has_sequence,
            // 자막은 C1에 넣는다. 재생 헤드에 이미 자막이 있으면 쓸 수 없다(FilmCraft와 같다).
            Command::AddCaption => self.project.sequence().is_some_and(|s| {
                s.caption_tracks()
                    .first()
                    .is_none_or(|t| t.caption_at(self.project.playhead()).is_none())
            }),
            Command::AddCaptionTrack => self.project.sequence().is_some(),
            Command::ShowAllCaptionTracks | Command::HideAllCaptionTracks => {
                let on = command == Command::ShowAllCaptionTracks;
                self.project
                    .sequence()
                    .is_some_and(|s| s.caption_tracks().iter().any(|t| t.visible != on))
            }
            Command::NextCaption => self.next_caption(true).is_some(),
            Command::PreviousCaption => self.next_caption(false).is_some(),
            // 고른 빈 구간이 있으면 그것을, 없으면 표시 사이의 빈 구간을 닫는다.
            Command::CloseGap => match self.project.gap() {
                Some(_) => self.project.can_close_gap(),
                None => self.project.sequence().is_some_and(|s| {
                    let (start, end) = s.marked_range();
                    !s.gaps(start, end).is_empty()
                }),
            },
            Command::GoToNextGap => self.next_gap(true, false).is_some(),
            Command::GoToPreviousGap => self.next_gap(false, false).is_some(),
            Command::GoToNextGapInTrack => self.next_gap(true, true).is_some(),
            Command::GoToPreviousGapInTrack => self.next_gap(false, true).is_some(),
            Command::MarkIn
            | Command::MarkOut
            | Command::GoToIn
            | Command::GoToOut
            | Command::ClearIn
            | Command::ClearOut
            | Command::ClearInOut
            | Command::MarkSplit(_) => has_sequence || self.source_focused(),
            // FilmCraft `has_split`: 시퀀스나 소스에 분할 표시가 있을 때.
            Command::GoToSplit(_) => {
                self.project.sequence().is_some_and(|s| !s.split_marks().is_empty())
                    || self
                        .source
                        .as_ref()
                        .is_some_and(|s| !self.project.source_split(s.asset).is_empty())
            }
            Command::AddEdit => self.project.can_add_edit(),
            Command::ExportFrame => has_sequence || self.source.as_ref().is_some_and(|s| s.picture.is_some()),
            Command::ExportEdl | Command::ExportTimeline(_) => self.project.sequence().is_some(),
            Command::ExportAaf | Command::ExportOmf => self.can_export_interchange(),
            Command::ExportAle => self.project.assets().iter().any(crate::interchange::loggable),
            Command::ExportCaptions => self.project.sequence().is_some_and(|s| !s.caption_tracks().is_empty()),
            Command::UploadToYoutube => has_sequence || self.youtube_busy(),
            Command::UploadFileToYoutube => true,
            Command::AddEditAllTracks => self.project.can_add_edit_all_tracks(),
            Command::ZoomIn | Command::ZoomToSequence => has_sequence,
            Command::ZoomOut => has_sequence && self.timeline.can_zoom_out(),
            Command::VoiceOverRecord => self.can_record_voice_over(),
            _ => true,
        }
    }

    /// 켜고 끄는 메뉴 항목이 켜져 있는지.
    fn checked(&self, command: Command) -> bool {
        if let Some(on) = self.multicam_checked(command) {
            return on;
        }
        match command {
            Command::Language(language) => katarina_i18n::current() == language,
            Command::WorkspaceEditing
            | Command::WorkspaceAssembly
            | Command::WorkspaceColor
            | Command::WorkspaceEffects
            | Command::WorkspaceAudio
            | Command::WorkspaceCaptions
            | Command::WorkspaceVertical
            | Command::WorkspaceAllPanels => crate::menu::WORKSPACES
                .iter()
                .any(|(c, w)| *c == command && *self.layout.workspace() == dock::WorkspaceId::BuiltIn(*w)),
            Command::UserWorkspace(n) => self
                .layout
                .user_workspaces()
                .get(n)
                .is_some_and(|name| *self.layout.workspace() == dock::WorkspaceId::User(name.clone())),
            Command::ToggleSnap => self.timeline.snapping(),
            Command::ToggleLinkedSelection => self.timeline.linked_selection(),
            Command::ShowThroughEdits => self.timeline.show_through_edits(),
            Command::PlaybackResolution(d) => self.viewed_monitor().1.resolution() == d,
            Command::PausedResolution(d) => self.viewed_monitor().1.paused_resolution() == d,
            Command::HighQualityPlayback => self.viewed_monitor().1.high_quality(),
            Command::DisplayMode(crate::monitor::DisplayMode::Comparison) => {
                self.program_view.display() == crate::monitor::DisplayMode::Comparison
            }
            Command::DisplayMode(mode) => self.viewed_monitor().1.display() == mode,
            Command::FullScreenProgram => self.cinema.is_some(),
            Command::Magnification(z) => {
                let zoom = self.viewed_monitor().1.zoom();
                zoom == z.map_or(crate::monitor::Zoom::Fit, crate::monitor::Zoom::Percent)
            }
            Command::ScaleToFrameSize => {
                let clips = self.selected_video_clips();
                !clips.is_empty() && clips.iter().all(|c| c.effects.scale_to_frame)
            }
            Command::TimeInterpolation(mode) => {
                let clips = self.selected_movie_clips();
                !clips.is_empty() && clips.iter().all(|c| c.effects.interpolation == mode)
            }
            Command::SafeMargins => self.viewed_monitor().1.safe_margins(),
            Command::ShowRulers => self.viewed_monitor().1.guides().show_rulers,
            Command::ShowGuides => self.viewed_monitor().1.guides().show_guides,
            Command::LockGuides => self.viewed_monitor().1.guides().lock,
            Command::SelectionFollowsPlayhead => self.prefs.selection_follows_playhead,
            Command::ToggleProxies => self.prefs.proxies,
            Command::RippleSequenceMarkers => self.project.ripple_markers(),
            Command::CopyPasteMarkers => self.project.copy_markers(),
            // 고른 클립이 모두 쓰이고 있으면 표시한다.
            Command::Enable => self.project.sequence().is_some_and(|s| {
                let selection = self.project.selection();
                !selection.is_empty() && selection.iter().all(|id| s.clip(*id).is_some_and(|(_, c)| !c.disabled))
            }),
            _ => false,
        }
    }

    fn say(&mut self, kind: MessageKind, text: impl Into<String>) {
        self.message = Some(Message {
            kind,
            text: text.into(),
        });
        self.ctx.request_repaint();
    }

    /// 백그라운드 작업의 결과를 받고, 플레이어 상태를 읽어 화면에 반영한다. 기다리지 않는다.
    fn pump(&mut self) {
        self.poll_persistence();
        self.overview.pump();
        self.pump_extraction();
        self.pump_audio_sync();
        self.pump_scene_detection();
        self.pump_ai();
        self.pump_youtube();
        self.pump_link_media();
        self.pump_normalize_mix();
        self.pump_proxies();
        self.pump_ingest();
        self.pump_render_files();
        self.pump_project_manager();
        self.pump_interchange_export();
        self.pump_remix();
        if let Some(result) = self.encoder_check.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.encoder_check = None;
            self.encoders = Some(result);
        }

        if let Some(update::UpdateStatus::Newer(found)) = self
            .update_check
            .as_ref()
            .and_then(|check| check.result.try_recv().ok())
        {
            self.new_version = Some(found);
            self.update_card = true;
        }
        self.pump_manual_update_check();
        self.pump_update();

        if let Some((result, place)) = self
            .importing
            .as_ref()
            .and_then(|import| import.result.try_recv().ok().map(|r| (r, import.place)))
        {
            let announce = self.importing.take().and_then(|import| import.announce);
            match result {
                Imported::Timeline(Ok(file)) => self.finish_timeline_import(file),
                Imported::Timeline(Err(error)) => self.say(MessageKind::Error, error),
                Imported::Proxy(item, Ok(info)) => self.finish_attach_proxy(item, info),
                Imported::Proxy(_, Err(ProbeError::Cancelled)) => {}
                Imported::Proxy(_, Err(error)) => self.say(MessageKind::Error, text::probe_error(&error)),
                Imported::Batch(batch) => {
                    self.finish_batch(batch, t!("미디어 브라우저에서 가져왔습니다."));
                }
                Imported::Dropped(batch, place) => self.finish_drop(batch, place),
                Imported::OpenInSource(Ok(info)) => self.finish_open_in_source(info),
                Imported::OpenInSource(Err(ProbeError::Cancelled)) => {}
                Imported::OpenInSource(Err(error)) => self.say(MessageKind::Error, text::probe_error(&error)),
                Imported::Media(Err(ProbeError::Cancelled)) => {}
                // 실패하면 프로젝트는 그대로 둔다.
                Imported::Media(Err(error)) => self.say(MessageKind::Error, text::probe_error(&error)),
                Imported::Media(Ok(info)) if place => self.place_from_file(info),
                Imported::Media(Ok(info)) => {
                    self.add_media(info);
                    if let Some(text) = announce {
                        self.say(MessageKind::Success, tf!("{text} · 프로젝트로 가져왔습니다.", text));
                    }
                }
            }
        }

        if let Some(status) = self
            .export
            .as_ref()
            .map(ExportJob::status)
            .filter(|s| !matches!(s, ExportStatus::Running { .. }))
        {
            self.export = None;
            // 성공했으면 자막 파일을 쓴다. 번인 그림 폴더는 자막 일을 버릴 때 지워진다.
            let job = std::mem::take(&mut self.export_captions);
            let captions = match matches!(status, ExportStatus::Succeeded(_)).then(|| job.write_sidecars()) {
                None | Some(Ok(0)) => None,
                Some(Ok(n)) => Some(tf!("자막 파일 {n}개를 만들었습니다.", n)),
                Some(Err(problem)) => Some(problem),
            };
            drop(job);
            match status {
                ExportStatus::Succeeded(path) => {
                    let mut text = tf!("내보내기 완료: {path}", path = path.display());
                    if let Some(captions) = captions {
                        text.push_str(&format!(" · {captions}"));
                    }
                    self.say(MessageKind::Success, text)
                }
                ExportStatus::Failed(error) => self.say(MessageKind::Error, text::export_error(&error)),
                ExportStatus::Cancelled => self.say(
                    MessageKind::Info,
                    t!("내보내기를 취소했습니다. 파일은 만들어지지 않았습니다."),
                ),
                ExportStatus::Running { .. } => unreachable!("filtered above"),
            }
        }
        self.pump_queue();
        // 남은 시간: 지금 내보내는 작업의 진행률을 기록한다.
        match self.export_progress() {
            Some(progress) => self.export_pace.observe(std::time::Instant::now(), progress),
            None => self.export_pace = Default::default(),
        }

        self.snapshot = self.player.as_ref().map(Player::poll);
        if let Some(snapshot) = &self.snapshot {
            self.project.set_playhead(snapshot.position);
            // 프로그램 모니터 전체 화면은 표시 모드와 상관없이 합성을 보인다.
            let display = if self.cinema.is_some() {
                crate::monitor::DisplayMode::Composite
            } else {
                self.program_view.display()
            };
            source::show_frame(
                &self.ctx,
                "preview",
                snapshot.frame.as_ref(),
                display,
                &mut self.texture,
                &mut self.shown,
            );
            if snapshot.playing {
                self.ctx.request_repaint();
            }
        }
        self.pump_source();
        self.pump_cameras();
        self.pump_comparison();
        self.pump_preset_play();
        self.pump_voice_over();

        // 오디오 미터: 두 모니터 가운데 재생 중인 쪽의 소리.
        let source_player = self.source.as_ref().and_then(|s| s.player.as_ref());
        let players: Vec<&Player> = self.player.iter().chain(source_player).collect();
        let playing = self.playing() || self.source.as_ref().is_some_and(|s| s.playing());
        let dt = self.ctx.input(|i| i.stable_dt);
        if self.meters.update(&players, playing, dt) {
            self.ctx.request_repaint();
        }
    }

    /// 검사에 통과한 영상을 프로젝트에 더하고 편집 화면으로 간다. 시퀀스가 없으면 그 영상으로
    /// 시퀀스를 만들어 전체를 놓는다. 이미 있으면 프로젝트 패널에만 더한다.
    fn add_media(&mut self, info: MediaInfo) {
        self.pause();
        let had_sequence = self.project.sequence().is_some();
        let name = info.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if self.project.apply(EditCommand::Import(info)).is_err() {
            return;
        }
        let imported = self.project.assets().last().map(|a| a.id);
        self.choose(imported);
        self.queue_auto_transcription(imported.as_slice());
        self.ingest(imported.as_slice());
        self.mode = Mode::Edit;
        if had_sequence {
            self.say(
                MessageKind::Info,
                tf!("‘{name}’을(를) 프로젝트에 더했습니다. 프로젝트 패널에서 두 번 눌러 소스 모니터에 연 뒤 ,(삽입)나 .(덮어쓰기)로 시퀀스에 넣으세요.", name),
            );
        } else {
            self.message = None;
            self.timeline.fit();
        }
        self.sync_player();
    }

    /// 그래픽 ▸ 새 레이어 ▸ 파일에서…: 가져온 원본을 재생 헤드에 그 길이만큼, 그 자리 클립들 위의 빈 비디오 트랙에
    /// (없으면 새 트랙) 영상만 놓는다. 그림이 없는 파일은 프로젝트에만 더한다.
    fn place_from_file(&mut self, info: MediaInfo) {
        let has_picture = info.video.is_some();
        self.pause();
        if self.project.apply(EditCommand::Import(info)).is_err() {
            return;
        }
        self.choose(self.project.assets().last().map(|a| a.id));
        if !has_picture {
            self.say(MessageKind::Error, t!("그림이 없는 파일입니다."));
            self.sync_player();
            return;
        }
        let (Some(seq), Some(asset)) = (self.project.sequence(), self.project.assets().last()) else {
            return;
        };
        let rate = seq.frame_rate();
        let frames = asset.info.placement_frames(rate);
        let at = self.project.playhead();
        let end = SeqFrame(at.0 + frames);
        let tracks = seq.video_tracks();
        let top = tracks
            .iter()
            .rposition(|t| t.clip_at(at).is_some())
            .map_or(0, |i| i + 1);
        let track = (top..tracks.len())
            .find(|&i| !tracks[i].locked && tracks[i].is_free(at, end, &[]))
            .map_or(katarina_core::PlaceTrack::New, |i| {
                katarina_core::PlaceTrack::Track(tracks[i].id)
            });
        let asset = asset.id;
        self.graphics.layers.clear();
        self.edit(EditCommand::Place {
            asset,
            source_in: katarina_core::Tick(0),
            frames,
            at,
            video: Some(track),
            audio: None,
            insert: false,
        });
    }

    /// 프로젝트를 바꿔 넣는다(새 프로젝트, 프로젝트 열기).
    fn replace_project(&mut self, project: Project, path: Option<PathBuf>) {
        self.pause();
        self.drop_voice_over();
        // 받아쓰기·추임새 판단의 결과와 자동 받아쓰기 차례는 앞 프로젝트의 항목을 가리킨다. 수집 복사도 그렇다.
        self.stop_ai();
        self.stop_ingest();
        self.project = project;
        self.render_files_for(path.as_deref());
        self.project_path = path;
        if let Some(p) = &mut self.persistence {
            p.resync();
        }
        self.choose(None);
        self.source = None;
        self.timeline_sequence = None;
        self.timeline_views.clear();
        self.message = None;
        // 숨긴 마커 색, 마커 패널의 선택, 열린 마커 편집은 프로젝트마다다(FilmCraft와 같다).
        self.markers_panel.new_project();
        self.marker_dialog = None;
        self.project_view.reset_tabs();
        self.mode = Mode::Edit;
        self.timeline.fit();
        self.sync_player();
    }

    /// 저장하지 않은 변경이 있으면 먼저 묻고, 없으면 바로 한다.
    fn after_saving(&mut self, then: Then) {
        if self.project.is_dirty() {
            self.prompt = Some(Prompt::Unsaved(then));
        } else {
            self.proceed(then);
        }
    }

    fn proceed(&mut self, then: Then) {
        match then {
            Then::NewProject => self.replace_project(Project::new(), None),
            Then::OpenProject => {
                self.pause();
                if let Some(path) = (self.services.pick_open_project)() {
                    self.open_project(path);
                }
            }
            Then::OpenPath(path) => self.open_project(path),
            Then::Recover(id) => self.recover(&id),
            Then::FromTemplate(path) => self.new_from_template(path),
            Then::Quit => {
                self.closing = true;
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Then::Restart => {
                if let Some(Updating::Installed(relaunch)) = &mut self.updating
                    && let Some(relaunch) = relaunch.take()
                {
                    relaunch();
                }
                self.closing = true;
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn open_project(&mut self, path: PathBuf) {
        self.pause();
        match project_file::read(&path) {
            Ok(mut project) => {
                // 설정 ▸ 타임라인 ▸ 프로젝트 열 때 열린 시퀀스 복원: 끄면 첫 시퀀스 하나만 연다(FilmCraft와 같다).
                let first = project.sequences().next().map(katarina_core::Sequence::id);
                if !self.prefs.settings.timeline.restore_open_sequences
                    && let Some(first) = first
                {
                    project.open_sequence(first);
                    for id in project.open_sequences().to_vec() {
                        if id != first {
                            project.close_sequence(id);
                        }
                    }
                }
                self.remember_project(&path);
                self.replace_project(project, Some(path));
                // 원본 파일이 없으면 미디어 연결 창으로 묻는다.
                self.open_link_media(true);
            }
            Err(error) => self.say(MessageKind::Error, text::project_read_error(&error)),
        }
    }

    /// 프로젝트를 저장한다. `choose`면(또는 아직 저장한 적이 없으면) 저장할 곳을 묻는다.
    /// 저장했으면 `true`.
    /// `kind` 모니터의 재생·일시 정지 해상도를 그 플레이어에 알린다.
    fn apply_resolution(&self, kind: MonitorKind) {
        let (player, view) = match kind {
            MonitorKind::Source => (self.source.as_ref().and_then(|s| s.player.as_ref()), &self.source_view),
            MonitorKind::Program => (self.player.as_ref(), &self.program_view),
        };
        if let Some(player) = player {
            set_resolutions(player, view);
        }
    }

    /// 보기 메뉴가 바꾸는 모니터: 소스 모니터에 포커스가 있으면 소스, 아니면 프로그램(FilmCraft와 같다).
    fn viewed_monitor(&self) -> (MonitorKind, &MonitorView) {
        if self.focused_panel() == Some(Panel::Source) {
            (MonitorKind::Source, &self.source_view)
        } else {
            (MonitorKind::Program, &self.program_view)
        }
    }

    fn viewed_monitor_mut(&mut self) -> &mut MonitorView {
        if self.focused_panel() == Some(Panel::Source) {
            &mut self.source_view
        } else {
            &mut self.program_view
        }
    }

    /// 파일 ▸ 사본 저장…: 고른 곳에 지금 프로젝트를 쓴다. 열린 프로젝트 파일과 저장 상태는 그대로다.
    fn save_copy(&mut self) {
        self.pause();
        let stem = self
            .project_path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map_or_else(|| t!("제목 없음").to_string(), |n| n.to_string_lossy().into_owned());
        let Some(path) =
            (self.services.pick_save_project)(&tf!("{stem} 사본.{ext}", stem, ext = project_file::EXTENSION))
        else {
            return;
        };
        let path = project_file::with_extension(path);
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        match project_file::write(&path, &self.project) {
            Ok(()) => self.say(MessageKind::Success, tf!("프로젝트 사본을 저장했습니다: {name}", name)),
            Err(error) => self.say(MessageKind::Error, tf!("저장하지 못했습니다: {error}", error)),
        }
    }

    fn save(&mut self, choose: bool) -> bool {
        self.pause();
        let path = match self.project_path.clone().filter(|_| !choose) {
            Some(path) => path,
            None => {
                let name = self.project_path.as_ref().and_then(|p| p.file_name()).map_or_else(
                    || tf!("제목 없음.{ext}", ext = project_file::EXTENSION),
                    |n| n.to_string_lossy().into_owned(),
                );
                match (self.services.pick_save_project)(&name) {
                    Some(path) => project_file::with_extension(path),
                    None => return false,
                }
            }
        };
        // 자동 저장 작업 스레드가 쓰고 있는 옛 상태가 이 저장을 덮지 못하게 그쪽을 거쳐 쓴다.
        let written = match &self.persistence {
            Some(p) => p.write_project(&path, &self.project),
            None => project_file::write(&path, &self.project),
        };
        match written {
            Ok(()) => {
                self.project.mark_saved();
                self.remember_project(&path);
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                self.render_files_saved(&path);
                self.project_path = Some(path);
                self.say(MessageKind::Success, tf!("저장했습니다: {name}", name));
                true
            }
            Err(error) => {
                self.say(MessageKind::Error, tf!("저장하지 못했습니다: {error}", error));
                false
            }
        }
    }

    /// 연 프로젝트를 최근 목록 맨 앞에 두고 설정 파일에 남긴다.
    fn remember_project(&mut self, path: &Path) {
        self.prefs.add_recent(path);
        self.save_prefs();
    }

    fn save_prefs(&self) {
        if let Some(file) = &self.services.preferences
            && let Err(error) = self.prefs.save(file)
        {
            log::warn!("could not save preferences: {error}");
        }
    }

    /// 최근 프로젝트(새것부터).
    pub fn recent_projects(&self) -> &[PathBuf] {
        &self.prefs.recent_projects
    }

    /// 메뉴에 보일 최근 프로젝트 이름.
    fn recent_names(&self) -> Vec<String> {
        self.prefs
            .recent_projects
            .iter()
            .map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned())
            .collect()
    }

    /// 편집 결과를 플레이어에 알린다. 소스 모니터에 연 시퀀스도 편집을 따라간다.
    fn sync_player(&mut self) {
        let plan = self.program_plan();
        if let Some(player) = &self.player {
            player.set_plan(plan.clone(), self.project.playhead());
        }
        self.sync_comparison(plan);
        self.sync_source_sequence();
        self.sync_camera_grid();
    }

    /// 보는 시퀀스가 바뀐 뒤: 모션 상자를 놓고 프로그램 모니터가 새 시퀀스를 보이게 한다.
    fn shown_sequence_changed(&mut self) {
        self.motion_box = None;
        self.mode = Mode::Edit;
        self.layout.show_panel(Panel::Timeline);
        // 다른 시퀀스의 화면이 남아 보이지 않게 비우고 새로 그린다.
        if let Some(player) = &self.player {
            player.set_plan(None, SeqFrame(0));
        }
        self.sync_player();
    }

    /// 중첩 클립의 시퀀스를 타임라인에 연다(재생 헤드는 바깥에서 보던 자리).
    fn reveal_nested(&mut self, clip: ClipId) {
        self.pause();
        if self.project.reveal_nested(clip).is_some() {
            self.shown_sequence_changed();
        }
    }

    fn pause(&mut self) {
        if self.playing()
            && let Some(player) = &self.player
        {
            player.pause();
            self.project.set_playhead(player.poll().position);
        }
    }

    /// 재생을 멈추고 재생 헤드를 옮긴다.
    fn seek(&mut self, to: SeqFrame) {
        self.pause();
        let before = self.project.playhead();
        self.project.set_playhead(to);
        if self.project.playhead() != before
            && let Some(player) = &self.player
        {
            player.seek(self.project.playhead());
        }
    }

    /// 재생을 멈추고 편집 명령을 실행한다. 사용자에게 알릴 실패는 알린다.
    fn edit(&mut self, command: EditCommand) {
        self.edit_with(command, false);
    }

    /// 편집을 적용한다. `continuing`이면 끌기처럼 앞 단계에 합친다. 소리만 바꾸는 믹서 편집(트랙 볼륨·팬·음소거·
    /// 솔로, 트랙 키프레임, 믹스 볼륨)은 재생을 멈추지 않고 지금 자리부터 새 소리로 이어 재생한다.
    fn edit_with(&mut self, command: EditCommand, continuing: bool) {
        self.applied(command, continuing);
    }

    /// [`Self::edit_with`]와 같다. 적용했으면 참.
    fn applied(&mut self, command: EditCommand, continuing: bool) -> bool {
        let live = mixer_edit(&command);
        // 마커는 화면과 소리를 바꾸지 않으므로 재생을 멈추지 않고 플레이어도 건드리지 않는다(FilmCraft와 같다). 대본
        // (받아쓰기, 화자 이름)도 그렇다: 자동 받아쓰기가 끝나도 재생이 멈추지 않는다.
        let marker = marker_edit(&command);
        if !live && !marker {
            self.pause();
        }
        let label = command.label();
        // 중첩이나 멀티 카메라로 만든 시퀀스는 프로젝트 패널에서 고른 채로 둔다(FilmCraft와 같다).
        let reveal = matches!(command, EditCommand::Nest { .. } | EditCommand::CreateMulticam { .. });
        let applied = if continuing {
            self.project.apply_continuing(command)
        } else {
            self.project.apply(command)
        };
        match applied {
            Ok(()) => {
                if reveal {
                    self.choose(self.project.sequences().last().map(|s| s.id()));
                }
                if marker {
                    // 플레이어의 계획은 그대로 둔다.
                } else if live {
                    if let Some(player) = &self.player {
                        player.replace_plan(self.project.render_plan().ok().map(Arc::new), self.project.playhead());
                    }
                    self.sync_source_sequence();
                } else {
                    self.sync_player();
                }
                true
            }
            Err(error) => {
                log::debug!("edit {label} failed: {error:?}");
                if let Some(message) = text::edit_error(&error) {
                    self.say(MessageKind::Error, message);
                }
                false
            }
        }
    }

    /// 여러 프로젝트 항목을 타임라인에 끌어 놓았다: `first`(타임라인이 낸 놓기)의 자리와 트랙에 `items`를 고른 순서대로
    /// 이어 놓는다(한 단계, FilmCraft와 같다). 놓지 못하는 항목에서 멈춘다.
    fn place_items(&mut self, first: EditCommand, items: Vec<AssetId>) {
        let EditCommand::Place {
            mut at,
            mut video,
            mut audio,
            insert,
            ..
        } = first
        else {
            return;
        };
        let mut placed: Vec<ClipId> = Vec::new();
        for item in items {
            // 빈은 놓을 수 없다.
            let (Some((source_in, frames)), Some(asset)) = (self.source_span(item), self.project.asset(item)) else {
                continue;
            };
            let (has_video, has_audio) = (asset.info.video.is_some(), asset.info.audio.is_some());
            let command = EditCommand::Place {
                asset: item,
                source_in,
                frames,
                at,
                video,
                audio,
                insert,
            };
            if !self.applied(command, !placed.is_empty()) {
                break;
            }
            placed.extend(self.project.selection());
            at = SeqFrame(at.0 + frames);
            // 처음 놓으며 만든 새 트랙에 다음 것도 놓는다.
            let Some(sequence) = self.project.sequence() else { break };
            use katarina_core::PlaceTrack;
            let made = |tracks: &[katarina_core::Track]| tracks.last().map(|t| PlaceTrack::Track(t.id));
            if has_video && video == Some(PlaceTrack::New) {
                video = made(sequence.video_tracks());
            }
            if has_audio && audio == Some(PlaceTrack::New) {
                audio = made(sequence.audio_tracks());
            }
        }
        if !placed.is_empty() {
            self.project.set_selection(placed);
        }
    }

    /// 그래픽 레이어를 더하거나 바꾼다. 더한 글자 레이어는 바로 고친다.
    fn graphic_action(&mut self, action: graphics::GraphicAction) {
        match action {
            graphics::GraphicAction::Add { layer, into, edit } => {
                let text = layer.as_text().is_some();
                let steps = self.project.history().len();
                let (clip, index, uid) = match into {
                    Some(clip) => {
                        let Some(g) = self
                            .project
                            .sequence()
                            .and_then(|s| s.clip(clip))
                            .and_then(|(_, c)| c.graphic.clone())
                        else {
                            return;
                        };
                        self.edit_with(EditCommand::AddGraphicLayer { clip, layer }, false);
                        (clip, g.layers.len(), g.next_uid())
                    }
                    None => {
                        let at = self.project.playhead();
                        self.edit_with(EditCommand::NewGraphic { layer, at }, false);
                        let Some(&clip) = self.project.selection().first() else {
                            return;
                        };
                        (clip, 0, 1)
                    }
                };
                if self.project.history().len() == steps {
                    return;
                }
                self.project.select(Some(clip));
                self.graphics.clip = Some(clip);
                self.graphics.layers = vec![index];
                self.graphics.edit = (edit && text).then_some(graphics::TextEdit {
                    clip,
                    uid,
                    caret: 0,
                    anchor: 0,
                    started: false,
                });
            }
            graphics::GraphicAction::Set {
                clip,
                layers,
                edit,
                dragging,
                at,
            } => {
                // 본 모습을 고친 것이면, 키프레임이 있는 값은 그 자리의 키프레임으로.
                let layers = match (at, self.project.sequence().and_then(|s| s.clip(clip))) {
                    (Some(t), Some((_, c))) if c.graphic.is_some() => {
                        let g = c.graphic.as_ref().expect("checked");
                        let canvas = (g.width, g.height);
                        layers
                            .into_iter()
                            .map(|(i, l)| match g.layers.get(i) {
                                Some(stored) => (i, stored.rebase(&stored.evaluated(t), &l, t, canvas)),
                                None => (i, l),
                            })
                            .collect()
                    }
                    _ => layers,
                };
                let continuing = dragging && !std::mem::take(&mut self.effects_drag_started);
                self.edit_with(EditCommand::SetGraphicLayers { clip, layers, edit }, continuing);
            }
        }
    }

    /// 그래픽 ▸ 자막을 그래픽으로 변환: 고른 자막들, 없으면 재생 헤드에 보이는 첫 자막. 놓인 마지막 클립과 그
    /// 글자 레이어를 고른다.
    fn upgrade_captions(&mut self) {
        let Some(seq) = self.project.sequence() else { return };
        let mut captions = self.project.selected_captions().to_vec();
        if captions.is_empty() {
            let at = self.project.playhead();
            captions.extend(seq.caption_tracks().iter().find_map(|t| t.caption_at(at)).map(|c| c.id));
        }
        if captions.is_empty() {
            self.say(MessageKind::Error, t!("변환할 자막을 고르세요."));
            return;
        }
        let steps = self.project.history().len();
        self.edit(EditCommand::UpgradeCaptions { captions });
        if self.project.history().len() != steps
            && let Some(&clip) = self.project.selection().last()
        {
            self.graphics.clip = Some(clip);
            self.graphics.layers = vec![0];
            self.graphics.edit = None;
        }
    }

    /// LUT 파일을 골라 색 보정에 넣는다. 읽을 수 없거나 .cube가 아니면 알린다.
    fn browse_lut(&mut self, clip: ClipId, index: usize, param: usize) {
        let Some(path) = (self.services.pick_lut)() else {
            return;
        };
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > katarina_core::LUT_MAX_BYTES as u64) {
            self.say(
                MessageKind::Error,
                tf!("LUT 파일 ‘{name}’이(가) 너무 큽니다(16MB까지).", name),
            );
            return;
        }
        let text = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|text| katarina_core::grade::CubeLut::parse(&text).map(|_| text));
        match text {
            Ok(text) => self.edit_with(
                EditCommand::SetFxExtra {
                    clip,
                    index,
                    param,
                    extra: Some(katarina_core::Extra::Lut { name, text }),
                },
                false,
            ),
            Err(error) => {
                log::warn!("could not read the LUT {}: {error}", path.display());
                self.say(
                    MessageKind::Error,
                    tf!(
                        "LUT 파일 ‘{name}’을(를) 읽을 수 없습니다. .cube 형식인지 확인하세요.",
                        name
                    ),
                );
            }
        }
    }

    /// 재생 헤드 앞(또는 뒤)의 가장 가까운 편집 지점: 클립 경계.
    fn edit_point(&self, forward: bool) -> Option<SeqFrame> {
        let points = self.project.sequence()?.edit_points();
        let at = self.project.playhead();
        if forward {
            points.into_iter().find(|&p| p > at)
        } else {
            points.into_iter().rev().find(|&p| p < at)
        }
    }

    fn start_import(&mut self) {
        if self.tools.is_err() || self.importing.is_some() {
            return;
        }
        self.pause();
        let Some(path) = (self.services.pick_import)() else {
            return;
        };
        self.import_path(path);
    }

    /// 가져오기로 고른 파일을 가져온다: 자막은 자막 트랙으로, 타임라인 문서는 새 시퀀스로, 그 밖은 프로젝트 항목으로.
    fn import_path(&mut self, path: PathBuf) {
        // 자막 파일(SRT)은 시퀀스에 새 자막 트랙으로 넣는다.
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("srt")) {
            return self.import_captions(&path);
        }
        // 타임라인 문서는 새 시퀀스로.
        if let Some(kind) = timeline_import::Binary::of(&path) {
            let known: Vec<PathBuf> = self.project.assets().iter().map(|a| a.info.path.clone()).collect();
            self.spawn_import(move |tools, cancel| {
                timeline_import::read_document(tools, &path, kind, &known, cancel).map(Imported::Timeline)
            });
            return;
        }
        if let Some(format) = Format::of(&path) {
            let known: Vec<PathBuf> = self.project.assets().iter().map(|a| a.info.path.clone()).collect();
            self.spawn_import(move |tools, cancel| {
                timeline_import::read_timeline(tools, &path, format, &known, cancel).map(Imported::Timeline)
            });
            return;
        }
        self.probe_import(path, None);
    }

    /// 파일 ▸ 이미지 시퀀스 가져오기…: 번호 붙은 사진 하나를 고르면 그 번호부터 폴더의 가장 큰 번호까지를 한 영상으로
    /// 가져온다.
    fn start_import_image_sequence(&mut self) {
        if !self.can_import() {
            return;
        }
        self.pause();
        if let Some(path) = (self.services.pick_import)() {
            self.probe_with(path, None, katarina_media::probe::probe_image_sequence);
        }
    }

    /// `path`를 작업 스레드에서 검사해 가져오기 시작한다. 다 가져오면 `announce`를 알린다. 이미 가져오는 중이면
    /// `false`.
    fn probe_import(&mut self, path: PathBuf, announce: Option<String>) -> bool {
        self.probe_with(path, announce, probe_cancellable)
    }

    /// [`Self::probe_import`]를 `probe`로 검사한다.
    fn probe_with(
        &mut self,
        path: PathBuf,
        announce: Option<String>,
        probe: fn(&FfmpegTools, &Path, &AtomicBool) -> Result<MediaInfo, ProbeError>,
    ) -> bool {
        let spawned = self.spawn_import(move |tools, cancel| Some(Imported::Media(probe(tools, &path, cancel))));
        if spawned && let Some(import) = &mut self.importing {
            import.announce = announce;
        }
        spawned
    }

    /// 가져오기 작업을 띄운다(`work`가 `None`을 주면 취소된 것이라 알리지 않는다). 이미 가져오는 중이면 `false`.
    fn spawn_import(
        &mut self,
        work: impl FnOnce(&FfmpegTools, &AtomicBool) -> Option<Imported> + Send + 'static,
    ) -> bool {
        let Ok(tools) = self.tools.clone() else { return false };
        if self.importing.is_some() {
            return false;
        }
        let (tx, result) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let (ctx, worker_cancel) = (self.ctx.clone(), cancel.clone());
        let thread = thread::spawn(move || {
            if let Some(done) = work(&tools, &worker_cancel) {
                let _ = tx.send(done);
            }
            ctx.request_repaint();
        });
        self.importing = Some(Import {
            result,
            cancel,
            thread,
            place: false,
            announce: None,
        });
        true
    }

    /// SRT 파일을 읽어 새 자막 트랙으로 넣는다.
    fn import_captions(&mut self, path: &std::path::Path) {
        let Some(rate) = self.project.sequence().map(|s| s.frame_rate()) else {
            self.say(
                MessageKind::Error,
                t!("자막을 넣을 시퀀스가 없습니다. 영상을 먼저 가져오세요."),
            );
            return;
        };
        let text = match std::fs::read(path) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(e) => {
                self.say(MessageKind::Error, tf!("자막 파일을 읽을 수 없습니다: {e}", e));
                return;
            }
        };
        let cues = katarina_core::parse_srt(&text, rate);
        if cues.is_empty() {
            self.say(MessageKind::Error, t!("자막 파일에서 자막을 찾지 못했습니다."));
            return;
        }
        // 겹치는 자막은 앞 자막 뒤로 잘리거나 빠지므로 새 트랙에 들어간 수를 알린다.
        self.edit(EditCommand::ImportCaptions { cues });
        if let Some(track) = self.project.sequence().and_then(|s| s.caption_tracks().last()) {
            let (name, count) = (track.name.clone(), track.captions().len());
            self.say(
                MessageKind::Info,
                tf!("자막 {count}개를 {name} 트랙으로 가져왔습니다.", count, name),
            );
        }
    }

    /// 영상 확인을 그만둔다. 작업 스레드가 ffprobe를 종료시키며, 기다리지 않고 바로 다음 가져오기를 받을 수 있다.
    fn cancel_import(&mut self) {
        if let Some(import) = self.importing.take() {
            import.cancel.store(true, Ordering::Release);
        }
    }

    fn run(&mut self, command: Command) {
        if !self.enabled(command) {
            log::debug!("{command:?} is not available now");
            return;
        }
        // 재생과 프레임 이동은 소스 패널에 포커스가 있으면 소스 모니터에 쓴다.
        let transport = matches!(
            command,
            Command::PlayStop
                | Command::ShuttleForward
                | Command::ShuttleReverse
                | Command::ShuttleStop
                | Command::SlowForward
                | Command::SlowReverse
                | Command::StepBack
                | Command::StepForward
                | Command::StepBack5
                | Command::StepForward5
                | Command::GoToStart
                | Command::GoToEnd
        );
        if transport && self.source_focused() && self.run_on(MonitorKind::Source, command) {
            return;
        }
        match command {
            Command::RippleDeleteHead => {
                let (clips, at) = (self.project.selection().to_vec(), self.project.playhead());
                self.edit(EditCommand::RippleDeleteHead { clips, at });
            }
            Command::SelectAllMatching => self.select_all_matching(),
            Command::PasteAttributes => self.open_paste_attributes(),
            Command::Group => {
                let clips = self.project.selection().to_vec();
                self.edit(EditCommand::Group { clips });
            }
            Command::ApplyDefaultTransitions => {
                let clips = self.project.selection().to_vec();
                self.edit(EditCommand::ApplyDefaultTransitions { clips });
            }
            Command::JoinThroughEdits => {
                let clips = self.project.selection().to_vec();
                self.edit(EditCommand::JoinThroughEdits { clips });
            }
            Command::ShowThroughEdits => self.timeline.toggle_through_edits(),
            Command::PlaybackResolution(_) | Command::PausedResolution(_) | Command::HighQualityPlayback => {
                let view = self.viewed_monitor_mut();
                match command {
                    Command::PlaybackResolution(d) => view.set_resolution(d),
                    Command::PausedResolution(d) => view.set_paused_resolution(d),
                    _ => view.toggle_high_quality(),
                }
                self.apply_resolution(self.viewed_monitor().0);
            }
            Command::Magnification(z) => self
                .viewed_monitor_mut()
                .set_zoom(z.map_or(crate::monitor::Zoom::Fit, crate::monitor::Zoom::Percent)),
            Command::SafeMargins => self.viewed_monitor_mut().toggle_safe_margins(),
            Command::ShowRulers => {
                let guides = self.viewed_monitor_mut().guides_mut();
                guides.show_rulers = !guides.show_rulers;
            }
            Command::ShowGuides => {
                let guides = self.viewed_monitor_mut().guides_mut();
                guides.show_guides = !guides.show_guides;
            }
            Command::LockGuides => {
                let guides = self.viewed_monitor_mut().guides_mut();
                guides.lock = !guides.lock;
            }
            Command::AddGuide => self.open_add_guide(),
            Command::SaveGuidesAsTemplate => self.open_save_guides(),
            Command::ManageGuides => self.open_manage_guides(),
            Command::ClearGuides => self.viewed_monitor_mut().guides_mut().clear(),
            Command::DisplayMode(crate::monitor::DisplayMode::Comparison) => self.show_comparison(),
            Command::DisplayMode(mode) => self.viewed_monitor_mut().set_display(mode),
            Command::SetComparisonReference => self.set_comparison_reference(self.project.playhead().0),
            Command::SelectionFollowsPlayhead => self.toggle_selection_follows_playhead(),
            Command::ReverseMatchFrame => self.reverse_match_frame(),
            Command::SimplifySequence => self.open_simplify(),
            Command::FrameHoldOptions => self.open_frame_hold_options(),
            Command::AutomateToSequence => self.open_automate(),
            Command::RevealInProject => self.reveal_in_project(),
            Command::ReplaceFromSource | Command::ReplaceFromSourceMatchFrame | Command::ReplaceFromBin => {
                self.replace_with_clip(command);
            }
            Command::Ungroup => {
                let clips = self.project.selection().to_vec();
                self.edit(EditCommand::Ungroup { clips });
            }
            Command::RemoveAttributes => self.open_remove_attributes(),
            Command::Find => self.open_find(),
            Command::FindNext => self.find_next(),
            Command::Duplicate => self.duplicate_items(self.duplicate_targets()),
            Command::Label(label) => {
                let (items, clips) = self.label_targets();
                self.edit(EditCommand::SetLabel { items, clips, label });
            }
            Command::SelectLabelGroup => self.select_label_group(),
            Command::RemoveUnused => {
                self.edit(EditCommand::RemoveUnused);
                self.forget_gone_items();
            }
            Command::ConsolidateDuplicates => {
                self.edit(EditCommand::ConsolidateDuplicates);
                self.forget_gone_items();
            }
            Command::NewLayer(crate::menu::NewLayer::FromFile) => {
                self.start_import();
                if let Some(import) = &mut self.importing {
                    import.place = true;
                }
            }
            Command::NewLayer(what) => {
                if let Some(action) = graphics::menu_new(self, what) {
                    self.mode = Mode::Edit;
                    self.apply(action);
                }
            }
            Command::AlignFrame(edge) => self.apply_opt(graphics::align(self, edge, graphics::AlignTo::Frame)),
            Command::AlignSelection(edge) => self.apply_opt(graphics::align(self, edge, graphics::AlignTo::Selection)),
            Command::AlignGroup(edge) => self.apply_opt(graphics::align(self, edge, graphics::AlignTo::Group)),
            Command::Distribute(how) => self.apply_opt(graphics::distribute(self, how, false)),
            Command::Arrange(how) => {
                if let Some(command) = graphics::arrange(self, how) {
                    self.edit(command);
                }
            }
            Command::SelectGraphic(next) => {
                if let Some(at) = graphics::select_graphic(self, next) {
                    self.seek(at);
                }
            }
            Command::SelectLayer(next) => graphics::select_layer(self, next),
            Command::ResetGraphic => self.apply_opt(graphics::reset_all(self)),
            Command::UpgradeCaptions => self.upgrade_captions(),
            Command::ClipVolume(up, many) => {
                // 0.1 dB 단위. 크게는 설정 ▸ 오디오 ▸ 큰 볼륨 조정(기본 6 dB).
                let large = (self.prefs.settings.audio.large_volume_adjustment * 10.0).round() as i32;
                let db = if many { large } else { 10 };
                let mut clips = Vec::new();
                if let Some(seq) = self.project.sequence() {
                    for id in self.project.selection() {
                        clips.extend(seq.linked(*id));
                    }
                }
                self.edit(EditCommand::AdjustClipVolume {
                    clips,
                    delta: if up { db } else { -db },
                });
            }
            Command::UpgradeToSourceGraphic => {
                if let Some(clip) = graphics::target_graphic(self) {
                    let steps = self.project.history().len();
                    self.edit(EditCommand::UpgradeToSourceGraphic { clip: clip.id });
                    // 프로젝트 패널에서 새 항목을 고른다.
                    if self.project.history().len() != steps {
                        self.choose(self.project.source_graphics().last().map(|a| a.id));
                    }
                }
            }
            Command::ReplaceFonts => self.open_fonts_dialog(),
            Command::ExportTemplate(_) => self.open_template_export(),
            Command::InstallTemplate => self.install_template(),
            Command::ResetGraphicDuration => {
                if let Some(clip) = graphics::target_graphic(self) {
                    self.edit(EditCommand::ResetGraphicDuration { clip: clip.id });
                }
            }
            Command::NewProject => self.after_saving(Then::NewProject),
            Command::NewSequence => self.open_new_sequence(),
            Command::NewBin => self.new_bin(),
            Command::NewSearchBin => self.open_search_bin_dialog(),
            Command::ProjectSettingsGeneral => self.open_project_settings(project_settings::Tab::General),
            Command::SaveAsTemplate => self.open_save_template(),
            Command::NewFromTemplate => self.open_pick_template(),
            Command::ProjectSettingsScratch => self.open_project_settings(project_settings::Tab::Scratch),
            Command::NewAdjustmentLayer => self.new_synthetic(katarina_core::Synthetic::Adjustment),
            Command::NewBarsAndTone => self.new_synthetic(katarina_core::Synthetic::BarsAndTone),
            Command::NewCountingLeader => self.new_synthetic(katarina_core::Synthetic::CountingLeader),
            Command::NewBlackVideo => self.new_synthetic(katarina_core::Synthetic::BlackVideo),
            Command::NewTransparentVideo => self.new_synthetic(katarina_core::Synthetic::TransparentVideo),
            Command::NewColorMatte => self.open_matte_dialog(),
            Command::OpenProject => self.after_saving(Then::OpenProject),
            // 프로젝트를 닫으면 빈 새 프로젝트가 된다(FilmCraft와 같다).
            Command::CloseProject | Command::CloseAllProjects => self.after_saving(Then::NewProject),
            Command::CloseAllOtherProjects => {}
            Command::Close => {
                if let Some(id) = self.project.active_sequence() {
                    self.pause();
                    self.project.close_sequence(id);
                    self.shown_sequence_changed();
                }
            }
            Command::OpenRecent(n) => {
                if let Some(path) = self.prefs.recent_projects.get(n).cloned() {
                    self.after_saving(Then::OpenPath(path));
                }
            }
            Command::ClearRecent => {
                self.prefs.recent_projects.clear();
                self.save_prefs();
            }
            Command::Save => {
                self.save(false);
            }
            Command::SaveAs => {
                self.save(true);
            }
            Command::RecoverUnsaved => self.recovery = Some(0),
            Command::LinkMedia => self.open_link_media(false),
            Command::MakeOffline => self.open_make_offline(),
            Command::SaveCopy => self.save_copy(),
            Command::SaveAll => {
                self.save(false);
            }
            Command::Revert => self.prompt = Some(Prompt::Revert),
            Command::NewBinFromSelection => {
                let items = self.chosen_project_items();
                self.edit(EditCommand::NewBinFromSelection { items });
            }
            Command::SequenceFromClip => {
                if let Some(item) = self.chosen_items().into_iter().find(|id| self.is_clip_item(*id)) {
                    self.edit(EditCommand::SequenceFromClip { item });
                }
            }
            Command::Preferences(page) => self.open_preferences(page),
            Command::KeyboardShortcuts => self.open_shortcuts(),
            Command::Language(language) => self.choose_language(language),
            Command::Import => self.start_import(),
            Command::ImportFromMediaBrowser => self.import_from_browser(),
            Command::ImportImageSequence => self.start_import_image_sequence(),
            Command::ExportMedia => self.mode = Mode::Export,
            Command::ExportEdl => self.export_edl(),
            Command::ExportAaf => self.open_interchange_export(false),
            Command::ExportOmf => self.open_interchange_export(true),
            Command::ExportTimeline(format) => self.export_timeline(format),
            Command::ExportAle => self.export_ale(),
            Command::ExportCaptions => self.open_caption_export(),
            Command::UploadToYoutube => self.open_youtube_upload(),
            Command::UploadFileToYoutube => self.open_youtube_file_upload(),
            Command::Undo | Command::Redo => {
                self.pause();
                let (done, what) = if command == Command::Undo {
                    (self.project.undo(), t!("실행 취소"))
                } else {
                    (self.project.redo(), t!("다시 실행"))
                };
                if let Some(label) = done {
                    self.sync_player();
                    self.say(MessageKind::Info, format!("{what}: {}", t_dyn(label)));
                }
            }
            // 프로젝트 패널에서는 고른 항목을 지운다(타임라인의 선택보다 먼저).
            Command::Clear if self.project_panel_clears() => {
                let items = self.project_items_to_clear();
                if !items.is_empty() {
                    self.ask_clear_items(items);
                }
            }
            // 프로젝트 패널에서는 보이는 항목을 모두 고른다(타임라인의 선택은 그대로다, FilmCraft와 같다).
            Command::SelectAll if self.project_panel_clears() => {
                self.chosen_assets = self.shown_item_ids();
                self.chosen_anchor = self.chosen_assets.first().copied();
            }
            Command::DeselectAll if self.project_panel_clears() => self.choose(None),
            // 효과 컨트롤에서는 고른 키프레임을 자르고 복사하고 지운다(프리미어와 같다).
            Command::Cut | Command::Copy | Command::Clear if !self.focused_keys().is_empty() => {
                let keys = self.focused_keys();
                if command != Command::Clear {
                    self.copy_keys(&keys);
                }
                if command != Command::Copy {
                    self.edit(EditCommand::DeleteKeyframes { keys });
                }
            }
            Command::Paste if self.can_paste_keys() => self.paste_keys(),
            // 고른 자막은 지우기나 리플 삭제로 지운다.
            Command::Clear | Command::RippleDelete
                if self.project.selection().is_empty() && !self.project.selected_captions().is_empty() =>
            {
                let captions = self.project.selected_captions().to_vec();
                self.edit(EditCommand::DeleteCaptions { captions });
            }
            Command::AddCaption => self.edit(EditCommand::AddCaption {
                at: self.project.playhead(),
            }),
            Command::AddCaptionTrack => self.edit(EditCommand::AddCaptionTrack),
            Command::ShowAllCaptionTracks | Command::HideAllCaptionTracks => {
                let on = command == Command::ShowAllCaptionTracks;
                self.edit(EditCommand::ShowCaptionTracks { on });
            }
            Command::NextCaption | Command::PreviousCaption => {
                if let Some(at) = self.next_caption(command == Command::NextCaption) {
                    self.seek(at);
                }
            }
            // 고른 전환은 지우기나 리플 삭제로 지운다(FilmCraft와 같다).
            Command::Clear | Command::RippleDelete
                if self.project.selection().is_empty() && !self.project.selected_transitions().is_empty() =>
            {
                let transitions = self.project.selected_transitions().to_vec();
                self.edit(EditCommand::RemoveTransitions { transitions });
            }
            Command::ApplyVideoTransition | Command::ApplyAudioTransition => {
                let kind = TransitionKind::for_track(if command == Command::ApplyVideoTransition {
                    TrackKind::Video
                } else {
                    TrackKind::Audio
                });
                self.edit(EditCommand::ApplyTransition {
                    kind,
                    at: self.project.playhead(),
                    clips: self.project.selection().to_vec(),
                });
            }
            Command::Clear | Command::RippleDelete | Command::CloseGap
                if self.project.selection().is_empty()
                    && let Some(gap) = self.project.gap() =>
            {
                // 고른 빈 구간은 지우기나 리플 삭제로 닫힌다(FilmCraft와 같다).
                self.edit(EditCommand::CloseGap {
                    track: gap.track,
                    at: gap.start,
                });
            }
            Command::CloseGap => self.edit(EditCommand::CloseGaps),
            Command::GoToNextGap
            | Command::GoToPreviousGap
            | Command::GoToNextGapInTrack
            | Command::GoToPreviousGapInTrack => {
                let forward = matches!(command, Command::GoToNextGap | Command::GoToNextGapInTrack);
                let in_track = matches!(command, Command::GoToNextGapInTrack | Command::GoToPreviousGapInTrack);
                if let Some(at) = self.next_gap(forward, in_track) {
                    self.seek(at);
                }
            }
            Command::Clear => {
                let clips = self.project.selection().to_vec();
                self.edit(EditCommand::Clear { clips });
            }
            Command::Copy => self.copy_selection(),
            Command::Cut => {
                self.copy_selection();
                let clips = self.project.selection().to_vec();
                self.edit(EditCommand::Cut { clips });
            }
            Command::Paste | Command::PasteInsert => {
                // 시퀀스 마커는 붙여 넣을 때도 복사/붙여넣기 시 시퀀스 마커 포함이 켜져 있어야 따라간다(FilmCraft와 같다).
                let mut clipboard = self.clipboard.clone();
                if !self.project.copy_markers() {
                    clipboard.markers.clear();
                }
                self.edit(EditCommand::Paste {
                    clipboard,
                    at: self.project.playhead(),
                    insert: command == Command::PasteInsert,
                });
            }
            Command::SelectAll => {
                let all = self
                    .project
                    .sequence()
                    .map(|s| s.clips().map(|c| c.id).collect())
                    .unwrap_or_default();
                self.project.set_selection(all);
            }
            Command::DeselectAll => self.project.set_selection(Vec::new()),
            Command::Enable => {
                let clips = self.project.selection().to_vec();
                self.edit(EditCommand::Enable { clips });
            }
            Command::AddMarker
            | Command::GoToNextMarker
            | Command::GoToPreviousMarker
            | Command::ClearMarker
            | Command::ClearMarkers
                if self.source_marker_owner().is_some() =>
            {
                self.run_source_marker(command)
            }
            Command::AddMarker => self.edit(EditCommand::AddMarker {
                at: self.project.playhead(),
            }),
            Command::GoToNextMarker | Command::GoToPreviousMarker => {
                if let Some(at) = self.next_marker(command == Command::GoToNextMarker) {
                    self.seek(SeqFrame(at));
                }
            }
            Command::ClearMarker => self.edit(EditCommand::ClearMarker {
                at: self.project.playhead(),
            }),
            Command::ClearMarkers => self.edit(EditCommand::ClearMarkers),
            // 1초(타임코드의 1초 프레임 수)짜리 범위 마커.
            Command::AddRangeMarker => {
                let len = self
                    .project
                    .sequence()
                    .map_or(1, |s| (s.frame_rate().as_f64().round() as i64).max(1));
                self.edit(EditCommand::AddRangeMarker {
                    at: self.project.playhead(),
                    len,
                });
            }
            // 끝 표시는 그 프레임까지다.
            Command::AddRangeMarkerInOut => {
                let marks = self.project.sequence_marks();
                if let (Some(start), Some(last)) = (marks.mark_in, marks.mark_out) {
                    self.edit(EditCommand::AddRangeMarker {
                        at: start,
                        len: last.0 + 1 - start.0,
                    });
                }
            }
            Command::AddChapterMarker => self.edit(EditCommand::AddChapterMarker {
                at: self.project.playhead(),
            }),
            Command::AddFlashCueMarker => self.flash_cue_dialog = Some(Default::default()),
            Command::ExportMarkersCsv => self.export_markers_csv(),
            Command::ShowAllMarkerColors => self.markers_panel.show_all_colors(),
            Command::RippleSequenceMarkers => {
                let on = !self.project.ripple_markers();
                self.project.set_ripple_markers(on);
            }
            Command::CopyPasteMarkers => {
                let on = !self.project.copy_markers();
                self.project.set_copy_markers(on);
            }
            Command::MarkSelection => self.mark_selection(),
            Command::Link => {
                if let Some(command) = self.link_change() {
                    self.edit(command);
                }
            }
            Command::MatchFrame => {
                if let Some(clip) = self.clip_at_playhead() {
                    self.open_clip_in_source(clip);
                }
            }
            Command::SpeedDuration => self.open_speed_dialog(),
            Command::EnableRemix => self.enable_remix(),
            Command::RemixProperties => self.open_remix_properties(),
            Command::RevertRemix => self.revert_remix(),
            Command::SceneEditDetection => self.open_scene_detection(),
            Command::AudioGain => self.open_gain_dialog(),
            Command::ExtractAudio => self.extract_audio(),
            Command::RenameClip => self.open_rename_dialog(),
            Command::AudioChannels => self.open_channels_dialog(),
            Command::ModifyTimecode => self.open_timecode_dialog(),
            Command::InterpretFootage => self.open_interpret_dialog(),
            Command::MakeSubclip => self.open_make_subclip(None),
            Command::EditSubclip => self.open_edit_subclip(None),
            Command::BreakoutToMono => {
                if let Some(asset) = self.breakout_target() {
                    let before = self.project.assets().len();
                    self.edit(EditCommand::BreakoutToMono { assets: vec![asset] });
                    // 만든 항목(마지막 것)을 고른다.
                    if self.project.assets().len() > before {
                        self.choose(self.project.assets().last().map(|a| a.id));
                    }
                }
            }
            Command::Nest => self.nest_dialog = Some(self.project.next_nested_name()),
            Command::MergeClips
            | Command::CreateMulticam
            | Command::EnableMulticam
            | Command::FlattenMulticam
            | Command::EditCameras
            | Command::Synchronize
            | Command::Camera(_)
            | Command::SelectCamera(_)
            | Command::CutToCamera(_)
            | Command::MulticamView
            | Command::MulticamRecord => {
                self.run_multicam(command);
            }
            Command::Transcribe
            | Command::CaptionsFromTranscript
            | Command::RemoveFillers
            | Command::RemovePauses
            | Command::AiSettings => {
                self.run_ai(command);
            }
            Command::RevealNested => {
                if let Some(clip) = self.project.nested_clip() {
                    self.reveal_nested(clip);
                }
            }
            Command::AddFrameHold => {
                let (clips, at) = (self.video_clips_at_playhead(), self.project.playhead());
                self.edit(EditCommand::AddFrameHold { clips, at });
            }
            Command::InsertFrameHoldSegment => {
                if let Some(&clip) = self.video_clips_at_playhead().first() {
                    let at = self.project.playhead();
                    self.edit(EditCommand::InsertFrameHoldSegment { clip, at });
                }
            }
            Command::FieldOptions => self.open_field_options(),
            Command::TimeInterpolation(mode) => {
                let clips = self.selected_movie_clips().iter().map(|c| c.id).collect();
                self.edit(EditCommand::TimeInterpolation { clips, mode });
            }
            Command::ScaleToFrameSize => {
                let on = !self.checked(command);
                let clips = self.selected_video_clips().iter().map(|c| c.id).collect();
                self.edit(EditCommand::ScaleToFrame { clips, on });
            }
            Command::FitToFrame | Command::FillFrame => {
                let clips = self.project.selection().to_vec();
                let (at, fill) = (self.project.playhead(), command == Command::FillFrame);
                self.edit(EditCommand::FitFrame { clips, at, fill });
            }
            Command::RippleDelete => {
                let clips = self.project.selection().to_vec();
                self.edit(EditCommand::RippleDelete { clips });
            }
            Command::Insert | Command::Overwrite => {
                self.run_on(MonitorKind::Source, command);
            }
            Command::Lift | Command::Extract | Command::MarkClip => {
                self.run_on(MonitorKind::Program, command);
            }
            Command::MarkIn
            | Command::MarkOut
            | Command::GoToIn
            | Command::GoToOut
            | Command::ClearIn
            | Command::ClearOut
            | Command::ClearInOut
            | Command::MarkSplit(_)
            | Command::GoToSplit(_) => {
                let kind = if self.source_focused() {
                    MonitorKind::Source
                } else {
                    MonitorKind::Program
                };
                self.run_on(kind, command);
            }
            Command::AddEdit => self.edit(EditCommand::AddEdit {
                at: self.project.playhead(),
            }),
            Command::AddEditAllTracks => self.edit(EditCommand::AddEditAllTracks {
                at: self.project.playhead(),
            }),
            Command::AddTracks => self.open_add_tracks(),
            Command::AddSubmix => self.edit(EditCommand::AddSubmix {
                channels: katarina_core::TrackChannels::Stereo,
            }),
            Command::NormalizeMix => self.open_normalize_mix(),
            Command::CreateProxies => self.open_create_proxies(),
            Command::ProjectManager => self.open_project_manager(),
            Command::AttachProxy => self.start_attach_proxy(),
            Command::DetachProxies => self.detach_proxies(),
            Command::ToggleProxies => self.toggle_proxies(),
            Command::RenderEffectsInToOut => self.render_previews(render_files::RenderMode::EffectsInToOut),
            Command::RenderInToOut => self.render_previews(render_files::RenderMode::InToOut),
            Command::RenderSelection => self.render_previews(render_files::RenderMode::Selection),
            Command::DeleteRenderFiles => self.delete_render_files(false),
            Command::DeleteRenderFilesInToOut => self.delete_render_files(true),
            Command::SequenceSettings => self.open_sequence_settings(),
            Command::MakeSubsequence => self.make_subsequence(),
            Command::TrimEdit => self.trim_edit(),
            Command::ToggleTrimType => self.toggle_trim_type(),
            Command::TrimBackward => self.trim_edit_points(katarina_core::TrimBy::Frames(-1)),
            Command::TrimForward => self.trim_edit_points(katarina_core::TrimBy::Frames(1)),
            Command::TrimBackwardMany => {
                self.trim_edit_points(katarina_core::TrimBy::Frames(-self.large_trim_offset()));
            }
            Command::TrimForwardMany => {
                self.trim_edit_points(katarina_core::TrimBy::Frames(self.large_trim_offset()));
            }
            Command::ExtendSelectedEdit => {
                let at = self.project.playhead();
                self.trim_edit_points(katarina_core::TrimBy::To(at));
            }
            Command::TrimToPlayhead(next, ripple) => {
                let (clips, at) = (self.project.selection().to_vec(), self.project.playhead());
                self.edit(EditCommand::TrimToPlayhead {
                    clips,
                    at,
                    next,
                    ripple,
                });
            }
            Command::ExtendEdit(next) => {
                let at = self.project.playhead();
                self.edit(EditCommand::ExtendEdit { at, next });
            }
            Command::DeleteTracks => self.open_delete_tracks(),
            Command::ToggleSnap => self.timeline.toggle_snapping(),
            Command::ToggleLinkedSelection => self.timeline.toggle_linked_selection(),
            Command::ZoomIn => self.timeline.zoom_in(self.project.playhead()),
            Command::ZoomOut => self.timeline.zoom_out(self.project.playhead()),
            Command::ZoomToSequence => self.timeline.fit(),
            Command::WorkspaceEditing
            | Command::WorkspaceAssembly
            | Command::WorkspaceColor
            | Command::WorkspaceEffects
            | Command::WorkspaceAudio
            | Command::WorkspaceCaptions
            | Command::WorkspaceVertical
            | Command::WorkspaceAllPanels => {
                self.mode = Mode::Edit;
                if let Some((_, workspace)) = crate::menu::WORKSPACES.iter().find(|(c, _)| *c == command) {
                    self.switch_workspace(dock::WorkspaceId::BuiltIn(*workspace));
                }
            }
            Command::UserWorkspace(n) => {
                self.mode = Mode::Edit;
                if let Some(name) = self.layout.user_workspaces().get(n).cloned() {
                    self.switch_workspace(dock::WorkspaceId::User(name));
                }
            }
            Command::SaveWorkspace => self.save_workspace_changes(),
            Command::SaveWorkspaceAs => self.open_save_workspace_as(),
            Command::EditWorkspaces => self.open_edit_workspaces(),
            Command::ResetWorkspace => {
                self.layout.reset();
                self.mode = Mode::Edit;
            }
            Command::ShowPanel(panel) => {
                self.mode = Mode::Edit;
                self.layout.show_panel(panel);
            }
            Command::OpenPresets => {
                self.mode = Mode::Edit;
                self.layout.show_panel(Panel::EffectPresets);
            }
            Command::ImportPresets => self.import_effect_presets(),
            Command::FindShorts => self.open_shorts(),
            Command::ReportIssue => self.ctx.open_url(egui::OpenUrl::new_tab(ISSUES_PAGE)),
            Command::RevealLogFiles => self.reveal_log_files(),
            Command::SystemReport => self.open_system_report(),
            Command::About => self.open_about(),
            Command::FullScreenProgram => self.toggle_full_screen_program(),
            Command::CheckForUpdates => self.check_for_updates(),
            Command::Quit => self.after_saving(Then::Quit),
            Command::VoiceOverRecord => self.toggle_voice_over(None),
            Command::VoiceOverSettings => self.open_voice_over_settings(),
            Command::PlayStop
            | Command::ShuttleForward
            | Command::ShuttleReverse
            | Command::ShuttleStop
            | Command::SlowForward
            | Command::SlowReverse => {
                self.run_on(MonitorKind::Program, command);
            }
            Command::StepBack => self.apply(Action::Step(-1)),
            Command::StepForward => self.apply(Action::Step(1)),
            Command::StepBack5 => self.apply(Action::Step(-self.step_many())),
            Command::StepForward5 => self.apply(Action::Step(self.step_many())),
            Command::PreviousEdit => {
                if let Some(at) = self.edit_point(false) {
                    self.seek(at);
                }
            }
            Command::NextEdit => {
                if let Some(at) = self.edit_point(true) {
                    self.seek(at);
                }
            }
            Command::GoToStart => self.seek(SeqFrame(0)),
            Command::GoToEnd => self.seek(SeqFrame(i64::MAX)),
            Command::Tool(tool) => self.tool = tool,
            Command::Deselect => {
                self.project.select(None);
                self.edit_points.clear();
            }
            Command::EditOriginal => {
                for path in self.original_files() {
                    (self.services.open_path)(&path);
                }
            }
            Command::MaximizeFrame => {
                if let Some(panel) = self.layout.maximized().or_else(|| self.layout.focused()) {
                    self.layout.toggle_maximize(panel);
                }
            }
            Command::MaximizeFrameUnderCursor => {
                let under = self.pointer.and_then(|p| self.layout.panel_at(p));
                if let Some(panel) = self.layout.maximized().or(under) {
                    self.layout.toggle_maximize(panel);
                }
            }
            // 단축키로 부르면 소스 모니터에 포커스가 있을 때는 소스, 아니면 프로그램(FilmCraft와 같다).
            Command::ExportFrame => self.open_frame_export(if self.source_focused() {
                MonitorKind::Source
            } else {
                MonitorKind::Program
            }),
        }
    }

    fn apply_opt(&mut self, action: Option<Action>) {
        if let Some(action) = action {
            self.apply(action);
        }
    }

    fn apply(&mut self, action: Action) {
        match action {
            // 마스크 펜으로 점을 찍는 중이면 실행 취소(메뉴 막대의 ⌘Z도)는 마지막 점을 뺀다.
            Action::Command(Command::Undo) if self.masks.pen_points() > 0 => {
                mask_overlay::apply(self, mask_overlay::MaskAction::PenBack)
            }
            Action::Command(command) => self.run(command),
            Action::Mode(mode) => self.mode = mode,
            Action::StartExport => self.start_export(),
            Action::SendToQueue => self.send_to_queue(),
            Action::QuickExport(anchor) => self.toggle_quick_export(anchor),
            Action::CancelImport => self.cancel_import(),
            Action::CancelExtraction => self.cancel_extraction(),
            Action::CancelAudioSync => self.cancel_audio_sync(),
            Action::CancelNormalizeMix => self.cancel_normalize_mix(),
            Action::CancelProxies => self.cancel_proxies(),
            Action::CancelIngest => self.cancel_ingest(),
            Action::CancelRender => self.cancel_render_files(),
            Action::CancelProjectManager => self.cancel_project_manager(),
            Action::CancelInterchangeExport => self.cancel_interchange_export(),
            Action::CancelRemix => self.cancel_remix(),
            Action::CancelSceneDetection => self.cancel_scene_detection(),
            Action::CancelAi => self.cancel_ai(),
            Action::CancelYoutube => self.cancel_youtube(),
            Action::CancelAnalysis => katarina_media::analysis::cancel(),
            Action::ResumeAnalysis => {
                katarina_media::analysis::resume();
                // 분석하지 않고 그린 화면을 다시 그린다.
                self.sync_player();
            }
            Action::CancelExport => match &self.export {
                Some(job) => job.cancel(),
                None => self.queue.cancel_current(),
            },
            Action::Seek(to) => self.seek(to),
            Action::RecordVoiceOver(track) => self.toggle_voice_over(track),
            Action::RemixTo(clip, frames) => self.remix_to_length(clip, frames),
            Action::Step(delta) => self.seek(SeqFrame(self.project.playhead().0 + delta)),
            // 클립을 고르거나 빈 곳을 누르면 고른 편집점도 놓는다(FilmCraft와 같다).
            Action::Select(clips) => {
                self.project.set_selection(clips);
                self.edit_points.clear();
                self.box_selected_clip();
            }
            Action::SelectEditPoint(point, add) => self.select_edit_point(point, add),
            Action::CopyKeys { keys, cut } => {
                self.copy_keys(&keys);
                if cut {
                    self.edit(EditCommand::DeleteKeyframes { keys });
                }
            }
            Action::PasteKeys => self.paste_keys(),
            Action::SelectGap(track, at) => {
                self.project.select_gap(track, at);
            }
            Action::SelectTransition(id, add) => self.project.select_transition(id, add),
            Action::DragTransition(kind) => self.transition_drag = Some(kind),
            Action::DragFx(kind) => self.fx_drag = Some(kind),
            Action::DragPreset(preset) => self.preset_drag = Some(preset),
            Action::ApplyPreset(preset) => {
                let clips = self.project.selection().to_vec();
                self.edit(EditCommand::ApplyPreset { clips, preset });
            }
            Action::PreviewPreset(preset) => self.toggle_preset_play(&preset),
            Action::ImportEffectPresets => self.import_effect_presets(),
            Action::UpdateApp => self.start_update(),
            Action::RestartToUpdate => self.after_saving(Then::Restart),
            Action::ExportEffectPreset(preset) => self.export_effect_preset(&preset),
            Action::DeleteEffectPreset(path) => {
                if let Err(e) = self.effect_presets.delete(&path) {
                    self.say(MessageKind::Error, e);
                }
            }
            Action::RenameEffectPreset(path) => self.open_preset_rename(&path),
            Action::SetEffectPresetName(path, name) => {
                if let Err(e) = self.effect_presets.rename(&path, &name) {
                    self.say(MessageKind::Error, e);
                }
            }
            Action::SavePreset(clip, part) => self.open_save_preset(clip, part),
            Action::ApplyTemplate(id, at, track) => self.apply_template(&id, at, track),
            Action::DropTemplate(at, track) => {
                if let Some(id) = self.templates.drag.take() {
                    self.apply_template(&id, Some(at), track);
                }
            }
            Action::RemoveTemplate(id) => self.remove_template(&id),
            Action::SetFx {
                clip,
                index,
                values,
                reset,
                dragging,
            } => {
                // 끄는 동안의 변경은 끌기를 시작한 뒤 첫 변경의 단계에 합친다.
                let continuing = dragging && !std::mem::take(&mut self.effects_drag_started);
                let at = self.project.playhead();
                self.edit_with(
                    EditCommand::SetFx {
                        clip,
                        index,
                        values,
                        reset,
                        at,
                    },
                    continuing,
                );
            }
            Action::SetFxExtra {
                clip,
                index,
                param,
                extra,
                dragging,
            } => {
                let continuing = dragging && !std::mem::take(&mut self.effects_drag_started);
                self.edit_with(
                    EditCommand::SetFxExtra {
                        clip,
                        index,
                        param,
                        extra,
                    },
                    continuing,
                );
            }
            Action::BrowseLut { clip, index, param } => self.browse_lut(clip, index, param),
            Action::Graphic(action) => self.graphic_action(action),
            Action::TransitionDuration(id) => self.open_transition_duration(id),
            Action::EffectsDragStarted => self.effects_drag_started = true,
            Action::SelectMotion(clip) => {
                self.motion_box = clip;
                // 효과(모션)와 마스크는 하나만 골라진다.
                if clip.is_some() {
                    self.masks.selected = None;
                }
            }
            Action::Mask(action) => mask_overlay::apply(self, action),
            Action::SetEffects {
                clip,
                effects,
                edit,
                dragging,
            } => {
                // 끄는 동안의 변경은 끌기를 시작한 뒤 첫 변경의 단계에 합친다.
                let continuing = dragging && !std::mem::take(&mut self.effects_drag_started);
                let at = self.project.playhead();
                self.edit_with(
                    EditCommand::SetEffects {
                        clip,
                        effects,
                        edit,
                        at,
                    },
                    continuing,
                );
            }
            Action::SelectCaption(id, add) => self.project.select_caption(id, add),
            Action::EditCaption(id) => {
                self.project.select_caption(id, false);
                self.focus_caption = Some(id);
                self.mode = Mode::Edit;
                self.layout.show_panel(Panel::Text);
            }
            Action::OpenSource(asset) => self.open_source(asset, 0),
            Action::OpenSequence(id) => {
                self.pause();
                if self.project.open_sequence(id) {
                    self.shown_sequence_changed();
                }
            }
            Action::CloseSequence(id) => {
                self.pause();
                self.project.close_sequence(id);
                self.shown_sequence_changed();
            }
            // 중첩 클립은 그 시퀀스를 타임라인에 연다(FilmCraft와 같다).
            Action::OpenClipInSource(clip) => {
                self.pause();
                if self.project.reveal_nested(clip).is_some() {
                    self.shown_sequence_changed();
                } else {
                    self.open_clip_in_source(clip);
                }
            }
            Action::Monitor(kind, event) => {
                // 프로그램 모니터를 만지면 프리셋 미리보기를 끝낸다.
                if kind == MonitorKind::Program && !matches!(event, MonitorEvent::Resolution(_)) {
                    self.preset_play = None;
                }
                match event {
                    MonitorEvent::Seek(at) => match kind {
                        MonitorKind::Source => self.seek_source(at),
                        MonitorKind::Program => self.seek(SeqFrame(at)),
                    },
                    MonitorEvent::Command(command) => {
                        if self.enabled(command) && !self.run_on(kind, command) {
                            self.run(command);
                        }
                    }
                    MonitorEvent::Marks(marks) => match kind {
                        MonitorKind::Source => self.set_source_marks(marks),
                        MonitorKind::Program => self.set_sequence_marks(marks),
                    },
                    MonitorEvent::DragSource { video, audio } => {
                        if let Some(asset) = self.source.as_ref().map(|s| s.asset) {
                            self.pause_source();
                            self.asset_drag = Some(AssetDrag {
                                asset,
                                video,
                                audio,
                                from_source: true,
                            });
                        }
                    }
                    MonitorEvent::Motion(MotionEvent::Changed { effects, started }) => {
                        if let Some(clip) = self.motion_box {
                            self.effects_drag_started |= started;
                            self.apply(Action::SetEffects {
                                clip,
                                effects,
                                edit: EffectEdit::Motion,
                                dragging: true,
                            });
                        }
                    }
                    MonitorEvent::Motion(MotionEvent::LetGo) => self.motion_box = None,
                    MonitorEvent::Camera(tile) => self.select_camera(tile),
                    MonitorEvent::CameraPage(by) => self.turn_camera_page(by),
                    MonitorEvent::Reference(frame) => self.set_comparison_reference(frame),
                    MonitorEvent::PictureDoubleClicked(at) => {
                        // 그 자리에 화면이 보이는 맨 위 클립을 고르고 모션 상자를 그린다.
                        if let Some(clip) = self.clip_picture_at(at) {
                            if !self.project.selection().contains(&clip) {
                                self.project.select(Some(clip));
                            }
                            self.motion_box = Some(clip);
                            self.masks.selected = None;
                            self.layout.show_panel(Panel::EffectControls);
                        }
                    }
                    MonitorEvent::Marker(id, action) => {
                        let owner = match kind {
                            MonitorKind::Source => self.source.as_ref().map(|s| MarkerOwner::Source(s.asset)),
                            MonitorKind::Program => self.project.active_sequence().map(MarkerOwner::Sequence),
                        };
                        if let Some(owner) = owner {
                            self.monitor_marker(owner, id, action);
                        }
                    }
                    MonitorEvent::Resolution(_) => self.apply_resolution(kind),
                }
            }
            Action::Edit(command) => self.edit(*command),
            Action::EditDrag(command, first) => self.edit_with(*command, !first),
            Action::EditEffect(command, dragging) => {
                let continuing = dragging && !std::mem::take(&mut self.effects_drag_started);
                self.edit_with(*command, continuing);
            }
            Action::ChooseAsset(asset, pick) => self.pick_item(asset, pick),
            Action::RenameItem(item) => self.open_item_rename(item),
            Action::MatteColor(item) => {
                self.choose(Some(item));
                self.open_matte_color(item);
            }
            Action::DuplicateItem(item) => self.duplicate_items(self.item_targets(item)),
            Action::MakeSubclip(item) => self.open_make_subclip(Some(item)),
            Action::EditSubclip(item) => self.open_edit_subclip(Some(item)),
            Action::ConvertToMaster(item) => self.edit(EditCommand::EditSubclip { item, subclip: None }),
            Action::LabelItem(item, label) => {
                let items = self.item_targets(item);
                self.edit(EditCommand::SetLabel {
                    items,
                    clips: Vec::new(),
                    label,
                });
            }
            Action::ClearItem(item) => self.ask_clear_items(self.item_targets(item)),
            Action::ShowBin(bin) => {
                self.project.show_bin(bin);
                self.project_view.search_bin = None;
                self.choose(None);
            }
            Action::OpenSearchBin(bin) => {
                // 검색 빈은 맨 위에 있다: 새로 생기는 항목은 맨 위로 간다.
                self.project.show_bin(None);
                self.project_view.search_bin = Some(bin);
                self.choose(None);
            }
            Action::DeleteSearchBin(bin) => {
                if self.project_view.search_bin == Some(bin) {
                    self.project_view.search_bin = None;
                }
                self.edit(EditCommand::DeleteSearchBin { bin });
            }
            Action::OpenBinTab(bin) => self.open_bin_tab(bin),
            Action::SwitchBinTab(tab) => self.switch_bin_tab(tab),
            Action::CloseBinTab(tab) => self.close_bin_tab(tab),
            Action::MoveToBin(items, bin) => self.edit(EditCommand::MoveToBin { items, bin }),
            Action::PlaceItems(first, items) => self.place_items(*first, items),
            Action::DropFiles(place) => self.import_dropped(self.dropped_files(), place),
            Action::DragAsset(asset) => {
                // 고른 것 가운데 하나를 끌면 고른 것 모두를 끈다.
                self.pick_item(asset, Pick::Keep);
                self.asset_drag = Some(AssetDrag {
                    asset,
                    video: true,
                    audio: true,
                    from_source: false,
                });
            }
            Action::HistoryTo(applied) => {
                self.pause();
                self.project.go_to_history(applied);
                self.sync_player();
            }
            Action::EditMarker(owner, id) => self.open_marker_dialog(owner, id),
            Action::Answer(answer) => self.answer(answer),
            Action::DismissMessage => self.message = None,
            Action::RetryTools => self.find_tools(),
        }
    }

    fn answer(&mut self, answer: Answer) {
        match (self.prompt.clone(), answer) {
            (Some(Prompt::Unsaved(then)), Answer::Save) => {
                self.prompt = None;
                if self.save(false) {
                    self.proceed(then);
                }
            }
            (Some(Prompt::Unsaved(then)), Answer::DontSave) => {
                self.prompt = None;
                self.proceed(then);
            }
            (Some(Prompt::ClearUsed(items)), Answer::ClearAnyway) => {
                self.prompt = None;
                self.clear_items(items);
            }
            (Some(Prompt::Revert), Answer::Revert) => {
                self.prompt = None;
                if let Some(path) = self.project_path.clone() {
                    self.open_project(path);
                }
            }
            (_, Answer::Cancel) => self.prompt = None,
            _ => {}
        }
    }

    /// ⌘L이 할 일: 고른 클립 중 하나라도 연결돼 있으면 연결을 풀고, 아니면 둘 이상을 연결한다
    /// (FilmCraft와 같다).
    fn link_change(&self) -> Option<EditCommand> {
        let sequence = self.project.sequence()?;
        let clips = self.project.selection().to_vec();
        let linked = clips
            .iter()
            .any(|id| sequence.clip(*id).is_some_and(|(_, c)| c.link.is_some()));
        if linked {
            Some(EditCommand::Unlink { clips })
        } else {
            (clips.len() >= 2).then_some(EditCommand::Link { clips })
        }
    }

    /// 재생 헤드 뒤(`forward`)나 앞의 가장 가까운 마커 시작(프레임). 소스 모니터에 포커스가 있으면 소스 마커다.
    /// 범위 마커의 끝은 서는 곳이 아니고, 끝에서 처음으로 돌아가지 않는다(FilmCraft와 같다).
    fn next_marker(&self, forward: bool) -> Option<i64> {
        let (starts, now): (Vec<i64>, i64) = match self.source_marker_owner() {
            Some(owner) => {
                let shown = self.owner_markers(owner)?;
                let now = self.source.as_ref()?.position();
                (shown.markers.iter().map(|m| shown.frames(m).0).collect(), now)
            }
            None => {
                let sequence = self.project.sequence()?;
                let now = self.project.playhead().0;
                (sequence.markers().iter().map(|m| m.at.0).collect(), now)
            }
        };
        if forward {
            starts.into_iter().filter(|m| *m > now).min()
        } else {
            starts.into_iter().filter(|m| *m < now).max()
        }
    }

    /// 마커 명령이 소스 마커에 쓰일 때(소스 모니터에 포커스가 있다) 그 주인.
    fn source_marker_owner(&self) -> Option<MarkerOwner> {
        self.source_focused()
            .then(|| self.source.as_ref().map(|s| MarkerOwner::Source(s.asset)))
            .flatten()
    }

    /// 재생 헤드에 마커가 있는지(선택한 마커 지우기).
    fn marker_at_playhead(&self) -> bool {
        match self.source_marker_owner() {
            Some(owner) => self.owner_markers(owner).is_some_and(|shown| {
                let now = self.source.as_ref().map_or(-1, |s| s.position());
                shown.markers.iter().any(|m| shown.frames(m).0 == now)
            }),
            None => self.project.sequence().is_some_and(|s| {
                let at = self.project.playhead();
                s.markers().iter().any(|m| m.at == at)
            }),
        }
    }

    /// 소스 모니터의 마커 명령(마커 추가, 다음·이전 마커, 선택한 마커 지우기, 마커 지우기).
    fn run_source_marker(&mut self, command: Command) {
        let Some(source) = &self.source else { return };
        let (asset, at) = (source.asset, source.rate.frame_to_tick(source.position()));
        match command {
            Command::AddMarker => self.edit(EditCommand::AddSourceMarker { asset, at }),
            Command::GoToNextMarker | Command::GoToPreviousMarker => {
                if let Some(frame) = self.next_marker(command == Command::GoToNextMarker) {
                    self.seek_source(frame);
                }
            }
            Command::ClearMarker => self.edit(EditCommand::ClearSourceMarkers { asset, at: Some(at) }),
            Command::ClearMarkers => self.edit(EditCommand::ClearSourceMarkers { asset, at: None }),
            _ => {}
        }
    }

    /// 마커 ▸ 선택 영역 표시: 고른 클립들의 첫 시작과 마지막 끝(그 앞 프레임)을 시작·끝으로.
    fn mark_selection(&mut self) {
        let clips = self.selected_clips();
        let (Some(start), Some(end)) = (
            clips.iter().map(|c| c.start.0).min(),
            clips.iter().map(|c| c.end().0).max(),
        ) else {
            return;
        };
        self.set_sequence_marks(katarina_core::Marks {
            mark_in: Some(start),
            mark_out: Some(end - 1),
        });
    }

    /// 재생 헤드 뒤(`forward`)나 앞의 가장 가까운 빈 구간 시작. `in_track`이면 대상 트랙의 빈
    /// 구간, 아니면 어느 트랙에도 클립이 없는 구간(FilmCraft와 같다).
    fn next_gap(&self, forward: bool, in_track: bool) -> Option<SeqFrame> {
        let sequence = self.project.sequence()?;
        let now = self.project.playhead();
        let gaps = if in_track {
            sequence
                .tracks()
                .filter(|t| t.targeted)
                .flat_map(|t| t.gaps())
                .collect()
        } else {
            sequence.gaps(SeqFrame(0), SeqFrame(sequence.duration()))
        };
        let starts = gaps.into_iter().map(|(start, _)| start);
        if forward {
            starts.filter(|g| *g > now).min()
        } else {
            starts.filter(|g| *g < now).max()
        }
    }

    /// 프로그램 모니터에 모션 상자를 그릴 클립: 선택 도구로, 모션을 고른 클립이 골라져 있고 재생 헤드
    /// 아래에 보일 때.
    fn motion_target(&self) -> Option<MotionTarget> {
        if self.tool != Tool::Selection {
            return None;
        }
        let id = self.motion_box.filter(|id| self.project.selection().contains(id))?;
        let sequence = self.project.sequence()?;
        let (track, clip) = sequence.clip(id)?;
        if track.kind != TrackKind::Video || !track.enabled || clip.disabled || !clip.contains(self.project.playhead())
        {
            return None;
        }
        self.picture_of(clip)
    }

    /// 영상 클립 하나(와 연결된 소리)를 골랐으면 그 클립에 모션 상자를 그린다. 그래픽 클립은 레이어마다 상자가 있어
    /// 빼고, 그 클립의 마스크를 고른 채면 마스크를 그대로 둔다.
    fn box_selected_clip(&mut self) {
        let clips = self.selected_video_clips();
        let [clip] = clips.as_slice() else { return };
        if clip.graphic.is_some() || self.masks.selected.is_some_and(|(masked, _)| masked == clip.id) {
            return;
        }
        self.motion_box = Some(clip.id);
        self.masks.selected = None;
    }

    /// 모션 상자 클립이 재생 헤드에서 보이는 원본 장(효과는 걸지 않은 것). 중첩 시퀀스와 합성 항목은 없다.
    fn motion_still(&mut self) -> Option<egui::TextureHandle> {
        let sequence = self.project.sequence()?;
        let (_, clip) = sequence.clip(self.motion_box?)?;
        if clip.graphic.is_some() || self.project.sequence_by_id(clip.asset).is_some() {
            return None;
        }
        let asset = self.project.asset(clip.asset)?;
        let at = clip.source_at(self.project.playhead(), sequence.frame_rate());
        self.overview.still(asset, asset.info.frame_rate.tick_to_frame(at))
    }

    /// 클립의 모션 상자 계산에 쓰는 값: 재생 헤드 자리의 효과(키프레임 반영). 영상이 없는 원본이면 `None`.
    fn picture_of(&self, clip: &katarina_core::Clip) -> Option<MotionTarget> {
        let source = match &clip.graphic {
            Some(g) => (g.width, g.height),
            None => {
                let video = self.project.asset(clip.asset)?.info.video.as_ref()?;
                (video.width, video.height)
            }
        };
        let sequence = self.project.sequence()?;
        let output = sequence.output();
        Some(MotionTarget {
            effects: clip.effects_at(self.project.playhead(), sequence.frame_rate()),
            source,
            sequence: (output.width, output.height),
        })
    }

    /// 재생 헤드에서 시퀀스 픽셀 `at`에 화면이 보이는 맨 위 클립.
    fn clip_picture_at(&self, at: eframe::egui::Pos2) -> Option<ClipId> {
        let sequence = self.project.sequence()?;
        let playhead = self.project.playhead();
        sequence
            .video_tracks()
            .iter()
            .rev()
            .filter(|t| t.enabled)
            .filter_map(|t| t.clip_at(playhead))
            .filter(|c| !c.disabled)
            .find(|c| self.picture_of(c).is_some_and(|t| crate::transform_box::covers(&t, at)))
            .map(|c| c.id)
    }

    /// 재생 헤드 뒤(`forward`)나 앞의 가장 가까운 자막 시작(모든 자막 트랙).
    fn next_caption(&self, forward: bool) -> Option<SeqFrame> {
        let sequence = self.project.sequence()?;
        let now = self.project.playhead();
        let starts = sequence
            .caption_tracks()
            .iter()
            .flat_map(|t| t.captions().iter().map(|c| c.start));
        if forward {
            starts.filter(|s| *s > now).min()
        } else {
            starts.filter(|s| *s < now).max()
        }
    }

    /// 고른 클립들.
    /// 고른 클립 가운데 비디오 트랙의 것.
    fn selected_video_clips(&self) -> Vec<katarina_core::Clip> {
        let sequence = self.project.sequence();
        self.selected_clips()
            .into_iter()
            .filter(|c| {
                sequence
                    .and_then(|s| s.clip(c.id))
                    .is_some_and(|(t, _)| t.kind == TrackKind::Video)
            })
            .collect()
    }

    /// 고른 영상 클립 가운데 동영상 원본의 것(시간 보간이 쓰이는 클립).
    fn selected_movie_clips(&self) -> Vec<katarina_core::Clip> {
        self.selected_video_clips()
            .into_iter()
            .filter(|c| {
                self.project
                    .asset(c.asset)
                    .is_some_and(|a| a.info.kind == katarina_core::MediaKind::Movie && a.info.synthetic.is_none())
            })
            .collect()
    }

    fn selected_clips(&self) -> Vec<katarina_core::Clip> {
        let Some(sequence) = self.project.sequence() else {
            return Vec::new();
        };
        self.project
            .selection()
            .iter()
            .filter_map(|id| sequence.clip(*id).map(|(_, c)| c.clone()))
            .collect()
    }

    /// 고른 영상 클립 중 재생 헤드가 안에 있는 것들(프레임 고정의 대상).
    fn video_clips_at_playhead(&self) -> Vec<ClipId> {
        let (Some(sequence), at) = (self.project.sequence(), self.project.playhead()) else {
            return Vec::new();
        };
        self.project
            .selection()
            .iter()
            .copied()
            .filter(|id| {
                sequence
                    .clip(*id)
                    .is_some_and(|(t, c)| t.kind == TrackKind::Video && c.contains(at))
            })
            .collect()
    }

    /// 재생 헤드 아래의 클립: 위 비디오 트랙부터, 다음 오디오 트랙(FilmCraft의 프레임 일치와 같다).
    fn clip_at_playhead(&self) -> Option<ClipId> {
        let sequence = self.project.sequence()?;
        let at = self.project.playhead();
        sequence
            .video_tracks()
            .iter()
            .rev()
            .chain(sequence.audio_tracks())
            .find_map(|t| t.clip_at(at))
            .map(|c| c.id)
    }

    /// 타임라인에서 고른 클립을 앱의 클립보드에 복사한다. Windows는 시스템 클립보드에 글자가 있을
    /// 때만 Ctrl+V가 붙여넣기로 들어오므로, FilmCraft와 같이 클립 이름을 시스템 클립보드에 올린다.
    fn copy_selection(&mut self) {
        let Some(sequence) = self.project.sequence() else {
            return;
        };
        let mut clipboard = sequence.copy(self.project.selection());
        if clipboard.is_empty() {
            return;
        }
        // 마커 ▸ 복사/붙여넣기 시 시퀀스 마커 포함: 복사한 구간의 시퀀스 마커도 함께.
        if self.project.copy_markers() {
            clipboard.markers = sequence.copy_markers(self.project.selection());
        }
        let names: Vec<String> = clipboard
            .clips
            .iter()
            .filter_map(|(_, _, clip)| self.project.asset(clip.asset).map(|a| a.name()))
            .collect();
        self.ctx.copy_text(names.join("\n"));
        self.clipboard = clipboard;
        self.key_clipboard = Default::default();
    }

    /// 효과 컨트롤에 포커스가 있고 입력란에 커서가 없을 때 고른 키프레임(편집 ▸ 잘라내기·복사·지우기가 다룬다).
    /// 효과 컨트롤에 보이는 클립의 것만(클립 선택이 바뀌면 앞 클립의 고른 키프레임은 보이지 않는다).
    fn focused_keys(&self) -> Vec<katarina_core::keyframe_edit::KeyRef> {
        if self.focused_panel() != Some(Panel::EffectControls) || self.ctx.text_edit_focused() {
            return Vec::new();
        }
        let (video, audio) = effect_controls::chosen(self);
        let shown: Vec<ClipId> = video.iter().chain(audio.iter()).map(|(c, _)| c.id).collect();
        let mut keys = effect_controls_keys::selected(&self.ctx);
        keys.retain(|k| shown.contains(&k.clip));
        keys
    }

    /// 키프레임을 복사한다. 클립을 복사해 둔 것은 비운다(프리미어처럼 클립보드가 하나다).
    /// Windows는 시스템 클립보드에 글자가 있을 때만 Ctrl+V가 붙여넣기로 들어오므로 클립처럼 글자를 올린다.
    fn copy_keys(&mut self, keys: &[katarina_core::keyframe_edit::KeyRef]) {
        if let Some(sequence) = self.project.sequence() {
            self.key_clipboard = sequence.copy_keyframes(keys);
            self.clipboard = Clipboard::default();
            if !self.key_clipboard.is_empty() {
                self.ctx.copy_text(tf!("키프레임 {n}개", n = keys.len()));
            }
        }
    }

    /// 편집 ▸ 붙여넣기가 키프레임을 붙이는지: 효과 컨트롤에 포커스가 있고, 복사한 키프레임과 보이는 클립이 있다.
    fn can_paste_keys(&self) -> bool {
        self.focused_panel() == Some(Panel::EffectControls)
            && !self.ctx.text_edit_focused()
            && !self.key_clipboard.is_empty()
            && effect_controls::chosen(self) != (None, None)
    }

    /// 복사한 키프레임을 효과 컨트롤의 클립들(고른 영상·소리 클립)에 붙여 넣는다: 가장 앞 키프레임이 재생 헤드에.
    fn paste_keys(&mut self) {
        let (video, audio) = effect_controls::chosen(self);
        let clips = video.iter().chain(audio.iter()).map(|(c, _)| c.id).collect();
        self.edit(EditCommand::PasteKeyframes {
            clips,
            keys: self.key_clipboard.clone(),
            at: self.project.playhead(),
        });
    }

    /// 단축키. 입력란에 글자를 치는 중에는 수식 키 없는 단축키와 편집(잘라내기·복사·붙여넣기·모두
    /// 선택)을 건너뛰어 입력란이 받게 한다. macOS 메뉴 막대가 받는 단축키(⌘·⌥ 조합)는 메뉴가
    /// 처리한다.
    fn shortcuts(&self, ui: &Ui, actions: &mut Vec<Action>) {
        if self.prompt.is_some()
            || self.track_dialog.is_some()
            || self.duration_dialog.is_some()
            || self.frame_dialog.is_some()
            || self.caption_dialog.is_some()
            || self.gain.is_open()
            || self.normalize_mix.is_open()
            || self.proxies.is_open()
            || self.channels_dialog.is_some()
            || self.marker_dialog.is_some()
            || self.flash_cue_dialog.is_some()
            || self.recovery.is_some()
            || self.preferences.is_some()
            || self.shortcut_editor.is_some()
            // 어떤 창(모달)이든 열려 있으면 키는 그 창 것이다(Escape는 창을 닫는다, 앞 프레임에 그린 창).
            || ui.ctx().memory(|m| m.top_modal_layer()).is_some()
            // 메뉴나 목록이 열려 있으면 키는 그쪽 것이다(Escape는 그것을 닫는다).
            || egui::Popup::is_any_open(ui.ctx())
        {
            return;
        }
        // 프로그램 모니터에서 그래픽 글자를 고치는 중이면 입력란처럼 다룬다.
        let typing = ui.ctx().egui_wants_keyboard_input() || self.graphics.editing();
        let text = ui.ctx().text_edit_focused() || self.graphics.editing();
        let native = self.integrated_titlebar();
        ui.input_mut(|input| {
            // 메뉴 막대가 받지 못하고 창으로 들어온 ⌘ 조합(진단용).
            for event in &input.events {
                if let Event::Key {
                    key,
                    modifiers,
                    pressed: true,
                    ..
                } = event
                    && modifiers.command
                {
                    log::debug!("key reached the window: {key:?} {modifiers:?}");
                }
            }
            // Windows·Linux에서는 Ctrl+X·C·V(Windows는 Shift+Delete 따위도)가 키 대신 잘라내기·복사·붙여넣기
            // 사건으로 들어온다. 누른 키를 쓰는 명령을 부른다.
            if !text {
                let held = input.modifiers;
                input.events.retain(|event| {
                    let Some(chord) = crate::keymap::clipboard_chord(event, held) else {
                        return true;
                    };
                    // Shift+Insert를 쓰는 명령이 없으면 Windows에서처럼 붙여넣기다.
                    let paste = matches!(event, Event::Paste(_)).then_some((Modifiers::COMMAND, Key::V));
                    if let Some(command) = self.keymap.owner(chord).or_else(|| self.keymap.owner(paste?)) {
                        actions.push(Action::Command(command));
                    }
                    false
                });
            }
            // 마스크 펜과 고른 마스크의 Esc·Return·Delete·Backspace를 단축키보다 먼저 받는다.
            if !typing {
                mask_overlay::take_keys(self, input, actions);
            }
            // 타임라인에서 끄는 중이면 Esc는 끌기를 취소한다(타임라인이 받는다).
            let dragging = self.timeline.is_dragging()
                || self.program_view.is_dragging()
                || self.source_view.is_dragging()
                || self.asset_drag.is_some();
            for (command, slot, (modifiers, key)) in self.keymap.bindings() {
                // 메뉴에 보이는 첫 단축키는 macOS 메뉴 막대가 받을 수 있다.
                if native && slot == 0 && native_menu_takes(command, KeyboardShortcut::new(modifiers, key)) {
                    continue;
                }
                if text && text_field_command(command) {
                    continue;
                }
                if command == Command::Deselect && dragging {
                    continue;
                }
                // 재생·셔틀은 누르고 있어도 한 번만 한다.
                let once = matches!(
                    command,
                    Command::PlayStop
                        | Command::ShuttleForward
                        | Command::ShuttleReverse
                        | Command::ShuttleStop
                        | Command::SlowForward
                        | Command::SlowReverse
                );
                let plain = !(modifiers.command || modifiers.ctrl || modifiers.alt);
                if typing && plain {
                    continue;
                }
                if consume(&mut input.events, modifiers, key, once) {
                    actions.push(Action::Command(command));
                }
            }
        });
    }

    /// 앱 안 업데이트를 시작한다(받는 중이거나 이미 설치했으면 그대로 둔다).
    /// 도움말 ▸ 업데이트 확인…: 이미 찾은 새 버전이 있으면 알림을 다시 띄우고, 아니면 지금 GitHub에 묻는다.
    fn check_for_updates(&mut self) {
        if self.new_version.is_some() {
            self.update_card = true;
            return;
        }
        if self.manual_update_check.is_some() {
            return;
        }
        self.say(MessageKind::Info, t!("새 버전을 확인하는 중…"));
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let (check, worker_cancel, ctx) = (self.services.check_update, cancel.clone(), self.ctx.clone());
        let thread = thread::spawn(move || {
            let _ = tx.send(check(&worker_cancel));
            ctx.request_repaint();
        });
        self.manual_update_check = Some(UpdateCheck {
            result: rx,
            cancel,
            thread,
        });
    }

    /// 도움말 ▸ 업데이트 확인…의 결과를 받는다: 새 버전이면 알림을, 아니면 최신인지 묻지 못했는지 알린다.
    fn pump_manual_update_check(&mut self) {
        let Some(status) = self
            .manual_update_check
            .as_ref()
            .and_then(|check| check.result.try_recv().ok())
        else {
            return;
        };
        if let Some(check) = self.manual_update_check.take() {
            let _ = check.thread.join();
        }
        match status {
            update::UpdateStatus::Newer(found) => {
                self.message = None;
                self.new_version = Some(found);
                self.update_card = true;
            }
            update::UpdateStatus::Latest => self.say(
                MessageKind::Success,
                tf!(
                    "최신 버전({version})을 쓰고 있습니다.",
                    version = env!("CARGO_PKG_VERSION")
                ),
            ),
            update::UpdateStatus::Failed => self.say(
                MessageKind::Error,
                t!("새 버전을 확인하지 못했습니다. 인터넷 연결을 확인해 주세요."),
            ),
        }
    }

    fn start_update(&mut self) {
        self.update_card = true;
        if matches!(self.updating, Some(Updating::Running { .. } | Updating::Installed(_))) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let (install, worker_cancel, ctx) = (self.services.install_update, cancel.clone(), self.ctx.clone());
        let thread = thread::spawn(move || {
            let progress = |fraction: f32| {
                let _ = tx.send(UpdateEvent::Progress(fraction));
                ctx.request_repaint();
            };
            let result = install(&progress, &worker_cancel);
            let _ = tx.send(UpdateEvent::Done(result));
            ctx.request_repaint();
        });
        self.updating = Some(Updating::Running {
            progress: 0.0,
            events: rx,
            cancel,
            thread,
        });
    }

    /// 업데이트 작업의 진행률과 결과를 받는다. 취소했으면 처음(알림만 있는 상태)으로 돌아간다.
    fn pump_update(&mut self) {
        let Some(Updating::Running { progress, events, .. }) = &mut self.updating else {
            return;
        };
        let mut done = None;
        while let Ok(event) = events.try_recv() {
            match event {
                UpdateEvent::Progress(fraction) => *progress = fraction,
                UpdateEvent::Done(result) => done = Some(result),
            }
        }
        let Some(result) = done else { return };
        let Some(Updating::Running { cancel, thread, .. }) = self.updating.take() else {
            return;
        };
        let _ = thread.join();
        self.updating = match result {
            Ok(relaunch) => Some(Updating::Installed(Some(relaunch))),
            Err(_) if cancel.load(Ordering::Acquire) => None,
            Err(error) => Some(Updating::Failed(error)),
        };
    }

    fn cancel_update(&mut self) {
        if let Some(Updating::Running { cancel, .. }) = &self.updating {
            cancel.store(true, Ordering::Release);
        }
    }

    /// 새 버전을 찾으면 오른쪽 아래, 상태 표시줄 위에 띄우는 알림. 작업하는 동안 찾아도 뜬다. "업데이트"를 누르면
    /// 앱 안에서 받아 설치하고(진행률과 취소), 다 되면 "다시 시작"을 보인다. 설치하지 못하면 까닭과 받는 곳
    /// 링크를 보인다.
    fn update_card(&mut self, ctx: &egui::Context) {
        let Some(name) = self.new_version.clone().filter(|_| self.update_card) else {
            return;
        };
        #[derive(PartialEq)]
        enum Do {
            Later,
            Update,
            Cancel,
            Restart,
            Download,
        }
        let mut pressed = None;
        let accent =
            |text: &str| egui::Button::new(RichText::new(text).color(egui::Color32::WHITE)).fill(theme::accent());
        egui::Area::new(egui::Id::unique("update-card"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::RIGHT_BOTTOM, vec2(-12.0, -(STATUS_HEIGHT + 12.0)))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width(260.0);
                    let (title, detail) = match &self.updating {
                        None => (
                            t!("새 버전이 나왔습니다").to_string(),
                            tf!("받을 수 있는 버전: {name}", name),
                        ),
                        Some(Updating::Running { .. }) => (
                            t!("업데이트하는 중").to_string(),
                            tf!("{name}을(를) 받고 있습니다.", name),
                        ),
                        Some(Updating::Installed(_)) => (
                            t!("업데이트를 설치했습니다").to_string(),
                            tf!("다시 시작하면 {name}이(가) 열립니다.", name),
                        ),
                        Some(Updating::Failed(error)) => (t!("업데이트하지 못했습니다").to_string(), error.clone()),
                    };
                    ui.label(RichText::new(title).font(theme::semibold(12.0)).color(theme::text()));
                    ui.label(RichText::new(detail).size(11.0));
                    if let Some(Updating::Running { progress, .. }) = &self.updating {
                        ui.add_space(4.0);
                        ui.add(egui::ProgressBar::new(*progress).desired_height(6.0));
                    }
                    ui.add_space(4.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        match &self.updating {
                            None => {
                                if ui.add(accent(t!("업데이트"))).clicked() {
                                    pressed = Some(Do::Update);
                                }
                                if ui.button(t!("나중에")).clicked() {
                                    pressed = Some(Do::Later);
                                }
                            }
                            Some(Updating::Running { .. }) => {
                                if ui.button(t!("취소")).clicked() {
                                    pressed = Some(Do::Cancel);
                                }
                            }
                            Some(Updating::Installed(_)) => {
                                if ui.add(accent(t!("다시 시작"))).clicked() {
                                    pressed = Some(Do::Restart);
                                }
                                if ui.button(t!("나중에")).clicked() {
                                    pressed = Some(Do::Later);
                                }
                            }
                            Some(Updating::Failed(_)) => {
                                if ui.button(t!("내려받기")).clicked() {
                                    pressed = Some(Do::Download);
                                }
                                if ui.button(t!("나중에")).clicked() {
                                    pressed = Some(Do::Later);
                                }
                            }
                        }
                    });
                });
            });
        match pressed {
            Some(Do::Later) => self.update_card = false,
            Some(Do::Update) => self.start_update(),
            Some(Do::Cancel) => self.cancel_update(),
            Some(Do::Restart) => self.after_saving(Then::Restart),
            Some(Do::Download) => {
                ctx.open_url(egui::OpenUrl::new_tab(update::DOWNLOAD_PAGE));
                self.update_card = false;
            }
            None => {}
        }
    }

    /// 상태 표시줄: 왼쪽에 알림이나 안내, 오른쪽에 내보내기 진행률과 새 버전 알림.
    fn status_bar(&self, ui: &mut Ui, rect: Rect, actions: &mut Vec<Action>) {
        ui.painter().rect_filled(rect, 0.0, theme::header_bg());
        let mut row = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect.shrink2(vec2(10.0, 0.0)))
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        row.spacing_mut().item_spacing.x = 8.0;
        row.style_mut().spacing.interact_size.y = 16.0;
        row.style_mut().spacing.button_padding = vec2(6.0, 0.0);
        if let Some(tag) = &self.new_version {
            let text = match &self.updating {
                None => {
                    if row.small_button(t!("업데이트")).clicked() {
                        actions.push(Action::UpdateApp);
                    }
                    tf!("새 버전({tag})이 나왔습니다.", tag)
                }
                Some(Updating::Running { progress, .. }) => {
                    let percent = (progress * 100.0).round();
                    tf!("업데이트를 받는 중({percent}%)", percent)
                }
                Some(Updating::Installed(_)) => {
                    if row.small_button(t!("다시 시작")).clicked() {
                        actions.push(Action::RestartToUpdate);
                    }
                    tf!("새 버전({tag})을 설치했습니다.", tag)
                }
                Some(Updating::Failed(_)) => {
                    row.hyperlink_to(RichText::new(t!("받기")).size(11.0), update::DOWNLOAD_PAGE);
                    tf!("새 버전({tag})이 나왔습니다.", tag)
                }
            };
            row.label(RichText::new(text).size(11.0).color(theme::text()));
        }
        if let Some(progress) = self.export_progress() {
            if row.small_button(t!("취소")).clicked() {
                actions.push(Action::CancelExport);
            }
            row.add(
                egui::ProgressBar::new(progress)
                    .desired_width(140.0)
                    .desired_height(8.0)
                    .fill(theme::accent()),
            );
            row.label(
                RichText::new(tf!(
                    "내보내는 중 {progress}",
                    progress = export_queue::progress_text(progress, self.export_pace.eta())
                ))
                .size(11.0)
                .color(theme::text_dim()),
            );
        }
        if self.importing.is_some() {
            if row.small_button(t!("가져오기 취소")).clicked() {
                actions.push(Action::CancelImport);
            }
            row.spinner();
            row.label(RichText::new(t!("영상 확인 중…")).size(11.0).color(theme::text_dim()));
        }
        if self.extracting.is_some() {
            if row.small_button(t!("오디오 추출 취소")).clicked() {
                actions.push(Action::CancelExtraction);
            }
            row.spinner();
            row.label(RichText::new(t!("오디오 추출 중…")).size(11.0).color(theme::text_dim()));
        }
        if self.audio_syncing() {
            if row.small_button(t!("소리로 맞추기 취소")).clicked() {
                actions.push(Action::CancelAudioSync);
            }
            row.spinner();
            row.label(
                RichText::new(t!("소리로 맞추는 중…"))
                    .size(11.0)
                    .color(theme::text_dim()),
            );
        }
        if self.normalize_mix.is_measuring() {
            if row.small_button(t!("믹스 트랙 노멀라이즈 취소")).clicked() {
                actions.push(Action::CancelNormalizeMix);
            }
            row.spinner();
            row.label(
                RichText::new(t!("믹스 피크 재는 중…"))
                    .size(11.0)
                    .color(theme::text_dim()),
            );
        }
        if let Some(status) = self.render_status() {
            if row.small_button(t!("렌더 취소")).clicked() {
                actions.push(Action::CancelRender);
            }
            row.spinner();
            row.label(RichText::new(status).size(11.0).color(theme::text_dim()));
        }
        if let Some((status, cancel)) = self.proxy_status() {
            if row.small_button(cancel).clicked() {
                actions.push(Action::CancelProxies);
            }
            row.spinner();
            row.label(RichText::new(status).size(11.0).color(theme::text_dim()));
        }
        if let Some(status) = self.ingest_status() {
            if row.small_button(t!("수집 취소")).clicked() {
                actions.push(Action::CancelIngest);
            }
            row.spinner();
            row.label(RichText::new(status).size(11.0).color(theme::text_dim()));
        }
        if let Some(status) = self.project_manager_status() {
            if row.small_button(t!("프로젝트 관리자 취소")).clicked() {
                actions.push(Action::CancelProjectManager);
            }
            row.spinner();
            row.label(RichText::new(status).size(11.0).color(theme::text_dim()));
        }
        if let Some(status) = self.interchange_export_status() {
            if row.small_button(t!("내보내기 취소")).clicked() {
                actions.push(Action::CancelInterchangeExport);
            }
            row.spinner();
            row.label(RichText::new(status).size(11.0).color(theme::text_dim()));
        }
        if let Some(status) = self.remix_status() {
            if row.small_button(t!("리믹스 취소")).clicked() {
                actions.push(Action::CancelRemix);
            }
            row.spinner();
            row.label(RichText::new(status).size(11.0).color(theme::text_dim()));
        }
        if let Some((cancel, status)) = self.ai_status() {
            if row.small_button(cancel).clicked() {
                actions.push(Action::CancelAi);
            }
            row.spinner();
            row.label(RichText::new(status).size(11.0).color(theme::text_dim()));
        }
        if let Some((cancel, status)) = self.youtube_status() {
            if row.small_button(cancel).clicked() {
                actions.push(Action::CancelYoutube);
            }
            row.spinner();
            row.label(RichText::new(status).size(11.0).color(theme::text_dim()));
        }
        // 장면 편집 감지: 클립 분석과 같은 길로 읽는다(그 진행을 보인다).
        if self.scene_detecting() {
            if row.small_button(t!("장면 편집 감지 취소")).clicked() {
                actions.push(Action::CancelSceneDetection);
            }
            row.spinner();
            let percent =
                katarina_media::analysis::progress().map_or(0, |(read, total)| (read * 100 / total.max(1)).min(99));
            row.label(
                RichText::new(tf!("장면 편집 감지 중… {percent}%", percent))
                    .size(11.0)
                    .color(theme::text_dim()),
            );
        // 클립을 분석하는 효과(워프 안정기·자동 리프레임·자동 정렬): 끝나야 그 클립이 보인다. 멈추면 다시 분석할
        // 때까지 그 효과 없이 보인다. 내보내기의 분석은 내보내기 취소로 멈춘다.
        } else if let Some((read, total)) = katarina_media::analysis::progress() {
            if self.export_progress().is_none() && row.small_button(t!("분석 취소")).clicked() {
                actions.push(Action::CancelAnalysis);
            }
            row.spinner();
            row.label(
                RichText::new(tf!(
                    "클립 분석 중… {percent}%",
                    percent = (read * 100 / total.max(1)).min(99)
                ))
                .size(11.0)
                .color(theme::text_dim()),
            );
        } else if katarina_media::analysis::cancelled() {
            if row.small_button(t!("다시 분석")).clicked() {
                actions.push(Action::ResumeAnalysis);
            }
            row.label(
                RichText::new(t!("클립 분석을 멈췄습니다."))
                    .size(11.0)
                    .color(theme::text_dim()),
            );
        }

        // 왼쪽: 알림, 도구 문제, 오디오 상태, 그 밖에는 도구 안내.
        row.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            let small = |text: &str, color| RichText::new(text).size(11.0).color(color);
            if let Some(message) = &self.message {
                let color = match message.kind {
                    MessageKind::Info => theme::text_dim(),
                    MessageKind::Success => theme::SUCCESS,
                    MessageKind::Error => theme::DANGER,
                };
                // 길면 잘라서 보여 주고, 전체는 마우스를 올리면 보인다. 누르면 닫힌다.
                let response = ui
                    .add(
                        egui::Label::new(small(&message.text, color))
                            .truncate()
                            .sense(Sense::click()),
                    )
                    .on_hover_text(&message.text);
                if response.clicked() {
                    actions.push(Action::DismissMessage);
                }
                return;
            }
            match (&self.tools, &self.encoders) {
                (Err(error), _) => {
                    ui.label(small(
                        &tf!(
                            "{error} 영상을 가져오거나 내보낼 수 없습니다. {hint}",
                            error = text::tool_error(error),
                            hint = text::ffmpeg_install_hint()
                        ),
                        theme::WARNING,
                    ));
                    if ui.small_button(t!("다시 확인")).clicked() {
                        actions.push(Action::RetryTools);
                    }
                    return;
                }
                (Ok(_), Some(Err(error))) => {
                    ui.label(small(&text::tool_error(error), theme::WARNING));
                    return;
                }
                _ => {}
            }
            let has_content = self.project.duration() > 0;
            match self.snapshot.as_ref().map(|s| &s.audio) {
                Some(AudioStatus::Muted(_)) if has_content => {
                    ui.label(small(
                        t!("오디오 장치를 사용할 수 없어 소리 없이 재생합니다."),
                        theme::WARNING,
                    ));
                }
                _ => {
                    ui.label(small(self.tool.hint(), theme::text_dim()));
                }
            }
        });
    }

    /// 질문 창: 저장하지 않은 변경, 찾을 수 없는 원본.
    fn prompt_dialog(&self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(prompt) = &self.prompt else { return };
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("prompt"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(400.0);
                match prompt {
                    Prompt::Unsaved(_) => {
                        ui.label(RichText::new(t!("변경 내용을 저장할까요?")).font(theme::semibold(15.0)));
                        ui.add_space(6.0);
                        let name = self
                            .project_path
                            .as_ref()
                            .and_then(|p| p.file_stem())
                            .map_or_else(|| t!("제목 없음").to_string(), |s| s.to_string_lossy().into_owned());
                        ui.label(tf!("저장하지 않으면 ‘{name}’의 변경 사항이 사라집니다.", name));
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            for (label, answer) in [
                                (t!("저장"), Answer::Save),
                                (t!("저장 안 함"), Answer::DontSave),
                                (t!("취소"), Answer::Cancel),
                            ] {
                                if ui.button(label).clicked() {
                                    actions.push(Action::Answer(answer));
                                }
                            }
                        });
                    }
                    Prompt::Revert => {
                        ui.label(RichText::new(t!("되돌리기")).font(theme::semibold(15.0)));
                        ui.add_space(6.0);
                        let name = self
                            .project_path
                            .as_ref()
                            .and_then(|p| p.file_name())
                            .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
                        ui.label(tf!("'{name}'의 변경 사항을 버릴까요?", name));
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if ui.button(t!("예")).clicked() {
                                actions.push(Action::Answer(Answer::Revert));
                            }
                            if ui.button(t!("아니요")).clicked() {
                                actions.push(Action::Answer(Answer::Cancel));
                            }
                        });
                    }
                    Prompt::ClearUsed(items) => {
                        let names: Vec<String> = items
                            .iter()
                            .filter_map(|id| self.item_name(*id))
                            .map(|name| format!("‘{name}’"))
                            .collect();
                        ui.label(RichText::new(t!("시퀀스에서 사용 중인 항목입니다")).font(theme::semibold(15.0)));
                        ui.add_space(6.0);
                        let bin = items.iter().any(|id| self.project.bins().iter().any(|b| b.id == *id));
                        let names = names.join(", ");
                        ui.label(if bin {
                            tf!(
                                "{names}을(를) 지우면 그 안의 항목과, 그 항목을 쓰는 클립도 모든 시퀀스에서 빠집니다. 파일은 지우지 않습니다.",
                                names
                            )
                        } else {
                            tf!(
                                "{names}을(를) 지우면 이 항목을 쓰는 클립도 모든 시퀀스에서 빠집니다. 파일은 지우지 않습니다.",
                                names
                            )
                        });
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if ui.button(t!("지우기")).clicked() {
                                actions.push(Action::Answer(Answer::ClearAnyway));
                            }
                            if ui.button(t!("취소")).clicked() {
                                actions.push(Action::Answer(Answer::Cancel));
                            }
                        });
                    }
                }
            });
        if modal.should_close() {
            actions.push(Action::Answer(Answer::Cancel));
        }
    }
}

/// `key`가 `modifiers`와 함께 눌렸으면 그 입력을 없애고 `true`.
///
/// Shift와 ⌥도 정확히 맞아야 한다(←와 Shift+←, Shift+1과 ⌥Shift+1은 다른 명령이다). 다만
/// `=`처럼 글자판에 따라 Shift를 눌러야 나오는 기호는 Shift를 따지지 않는다. Shift+1처럼
/// 수식 키 때문에 다른 글자가 되는 숫자 키는 물리 키로도 맞춘다.
/// 입력란에 커서가 있을 때 그 입력란이 받는 편집 명령.
/// 소리만 바꾸는 오디오 트랙 믹서 편집인지(재생을 멈추지 않는다).
fn mixer_edit(command: &EditCommand) -> bool {
    use katarina_core::TrackChange;
    match command {
        EditCommand::SetStripValue { .. }
        | EditCommand::SetAutomation { .. }
        | EditCommand::AddTrackKeyframe { .. }
        | EditCommand::MoveTrackKeyframe { .. }
        | EditCommand::DeleteTrackKeyframe { .. }
        | EditCommand::AddSubmix { .. }
        | EditCommand::DeleteSubmix { .. }
        | EditCommand::SetOutput { .. }
        | EditCommand::NormalizeMix { .. } => true,
        EditCommand::Track { change, .. } => matches!(
            change,
            TrackChange::Mute(_) | TrackChange::Solo(_) | TrackChange::Channels(_) | TrackChange::RecordArm(_)
        ),
        _ => false,
    }
}

/// 마커만 바꾸는 편집인지(재생을 멈추지 않는다).
fn marker_edit(command: &EditCommand) -> bool {
    matches!(
        command,
        EditCommand::AddMarker { .. }
            | EditCommand::AddRangeMarker { .. }
            | EditCommand::AddChapterMarker { .. }
            | EditCommand::AddFlashCueMarker { .. }
            | EditCommand::EditMarkers { .. }
            | EditCommand::DeleteMarkers { .. }
            | EditCommand::ClearMarker { .. }
            | EditCommand::ClearMarkers
            | EditCommand::AddSourceMarker { .. }
            | EditCommand::ClearSourceMarkers { .. }
            | EditCommand::SetTranscripts { .. }
            | EditCommand::RenameSpeaker { .. }
    )
}

fn text_field_command(command: Command) -> bool {
    matches!(
        command,
        Command::Cut
            | Command::Copy
            | Command::Paste
            | Command::PasteInsert
            | Command::SelectAll
            | Command::DeselectAll
    )
}

/// 입력란에 커서가 있으면 메뉴의 잘라내기·복사·붙여넣기·모두 선택을 그 입력란에 넘긴다
/// (FilmCraft와 같다). 넘겼으면 참이다.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn to_text_field(ctx: &egui::Context, command: Command) -> bool {
    if !ctx.text_edit_focused() || !text_field_command(command) {
        return false;
    }
    match command {
        Command::Cut => ctx.input_mut(|i| i.events.push(Event::Cut)),
        Command::Copy => ctx.input_mut(|i| i.events.push(Event::Copy)),
        Command::Paste | Command::PasteInsert => ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste),
        Command::SelectAll => {
            use egui::text::{CCursor, CCursorRange};
            if let Some(id) = ctx.memory(|m| m.focused())
                && let Some(mut state) = egui::TextEdit::load_state(ctx, id)
            {
                state
                    .cursor
                    .set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(usize::MAX))));
                state.store(ctx, id);
            }
        }
        _ => {}
    }
    true
}

/// macOS 메뉴 막대가 `command`의 단축키를 받는지(그러면 창은 그 키를 건너뛴다).
fn native_menu_takes(command: Command, shortcut: KeyboardShortcut) -> bool {
    #[cfg(target_os = "macos")]
    {
        crate::native_menu::takes(command, shortcut)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (command, shortcut);
        false
    }
}

fn consume(events: &mut Vec<Event>, modifiers: Modifiers, key: Key, once: bool) -> bool {
    let symbol = matches!(key, Key::Equals | Key::Minus | Key::Plus | Key::Backslash);
    let mut found = None;
    events.retain(|event| {
        let hit = found.is_none()
            && matches!(
                event,
                Event::Key { key: k, physical_key, modifiers: m, pressed: true, .. }
                    if (*k == key || *physical_key == Some(key))
                        && m.matches_logically(modifiers)
                        // egui는 ⌘ 단축키에 ⌃가 더 눌려도 맞다고 본다(⌃⌘N이 ⌘N을 부른다). macOS에서 ⌘와 함께 누른
                        // ⌃는 단축키에 있을 때만 맞는다(FilmCraft와 같다).
                        && !(m.mac_cmd && m.ctrl && !modifiers.ctrl)
                        && (symbol || (m.shift == modifiers.shift && m.alt == modifiers.alt))
            );
        if hit {
            found = Some(matches!(event, Event::Key { repeat: true, .. }));
        }
        !hit
    });
    // 누르고 있어 되풀이된 입력은 `once`면 삼키기만 한다(재생·셔틀은 한 번 누르면 한 번, FilmCraft와 같다).
    found.is_some_and(|repeat| !(once && repeat))
}

impl eframe::App for KatarinaApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        file_drop::pointer_events(ctx, raw_input, &mut self.files_hovering);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.follow_appearance(ui.ctx());
        self.pump();
        self.settle_edit_points();
        let mut actions = Vec::new();
        // 창 닫기 단추나 ⌘Q로 닫을 때도 저장하지 않은 변경을 묻는다.
        if ui.ctx().input(|i| i.viewport().close_requested()) && !self.closing && self.project.is_dirty() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.prompt = Some(Prompt::Unsaved(Then::Quit));
        }
        #[cfg(target_os = "macos")]
        if let Some(menu) = &self.native_menu {
            for command in menu.take_commands() {
                log::debug!("menu bar: {command:?}");
                if !to_text_field(ui.ctx(), command) {
                    actions.push(Action::Command(command));
                }
            }
        }
        self.pointer = ui.ctx().input(|i| i.pointer.latest_pos());
        self.timeline.file_target = false;
        // 키보드 단축키 창이 키를 기다리면 패널보다 먼저 받는다.
        self.record_shortcut(ui.ctx());
        self.cinema_keys(ui.ctx());
        self.shortcuts(ui, &mut actions);

        // 프로그램 모니터 전체 화면이면 머리말·패널·상태 표시줄 대신 시퀀스 그림만 그린다.
        if self.cinema.is_some() {
            self.cinema_ui(ui, &mut actions);
        } else {
            let full = ui.max_rect();
            ui.painter().rect_filled(full, 0.0, theme::app_bg());
            let header_rect = Rect::from_min_size(full.min, vec2(full.width(), header::HEIGHT));
            let title = self.title();
            let recent = self.recent_names();
            let workspaces = self.layout.user_workspaces();
            let events = Header {
                mode: self.mode,
                title: &title,
                integrated_titlebar: self.integrated_titlebar(),
                menu: menu::MenuState {
                    enabled: &|command| self.enabled(command),
                    checked: &|command| self.checked(command),
                    shortcut: &|command| self.keymap.first(command),
                    recent: &recent,
                    workspaces: &workspaces,
                },
            }
            .show(ui, header_rect);
            actions.extend(events.into_iter().map(|event| match event {
                header::Event::Mode(mode) => Action::Mode(mode),
                header::Event::Command(command) => Action::Command(command),
                header::Event::QuickExport(anchor) => Action::QuickExport(anchor),
            }));

            let body = Rect::from_min_max(
                pos2(full.min.x + 1.0, header_rect.max.y + 1.0),
                pos2(full.max.x - 1.0, full.max.y - STATUS_HEIGHT - 2.0),
            );
            let mut content = ui.new_child(egui::UiBuilder::new().max_rect(body).id_salt("body"));
            content.set_clip_rect(body.intersect(ui.clip_rect()));
            match self.mode {
                Mode::Edit => {
                    let mut layout = std::mem::take(&mut self.layout);
                    layout.show(
                        &mut content,
                        &mut panels::Body {
                            app: self,
                            actions: &mut actions,
                        },
                    );
                    self.layout = layout;
                }
                Mode::Import => self.import_page(&mut content, body, &mut actions),
                Mode::Export => self.export_page(&mut content, body, &mut actions),
            }

            let status = Rect::from_min_max(pos2(full.min.x, full.max.y - STATUS_HEIGHT), full.max);
            self.status_bar(ui, status, &mut actions);
            self.update_card(ui.ctx());
        }
        self.prompt_dialog(ui.ctx(), &mut actions);
        self.tracks_dialog(ui.ctx(), &mut actions);
        self.sequence_dialog(ui.ctx(), &mut actions);
        self.speed_dialog(ui.ctx(), &mut actions);
        self.gain_dialog(ui.ctx(), &mut actions);
        self.normalize_mix_dialog(ui.ctx());
        self.create_proxies_dialog(ui.ctx());
        self.project_manager_dialog(ui.ctx());
        self.interchange_export_dialog(ui.ctx());
        self.remix_dialog(ui.ctx());
        self.poll_sound_analysis(&mut actions);
        self.rename_dialog(ui.ctx(), &mut actions);
        self.preset_dialogs(ui.ctx(), &mut actions);
        self.attributes_dialog(ui.ctx(), &mut actions);
        self.simplify_dialog(ui.ctx());
        self.frame_hold_dialog(ui.ctx());
        self.system_report_dialog(ui.ctx());
        self.automate_dialog(ui.ctx());
        self.guide_dialog(ui.ctx());
        self.timecode_dialog(ui.ctx());
        self.interpret_dialog(ui.ctx());
        self.subclip_dialog(ui.ctx());
        self.scene_dialog(ui.ctx());
        self.ai_dialogs(ui.ctx());
        self.youtube_dialog(ui.ctx());
        self.link_media_dialog(ui.ctx());
        self.make_offline_dialog(ui.ctx());
        self.field_options_dialog(ui.ctx());
        self.find_dialog(ui.ctx());
        self.search_bin_dialog(ui.ctx());
        self.project_settings_dialog(ui.ctx());
        self.project_template_dialog(ui.ctx());
        self.workspace_dialog(ui.ctx());
        self.about_dialog(ui.ctx());
        self.shorts_window(ui.ctx());
        self.audio_channels_dialog(ui.ctx(), &mut actions);
        self.nest_dialog(ui.ctx(), &mut actions);
        self.multicam_dialogs(ui.ctx(), &mut actions);
        self.synthetic_dialogs(ui.ctx());
        self.text_properties_dialog(ui.ctx());
        self.fonts_dialog(ui.ctx());
        self.template_export_dialog(ui.ctx());
        self.transition_duration_dialog(ui.ctx(), &mut actions);
        self.frame_export_dialog(ui.ctx());
        self.marker_dialog(ui.ctx());
        self.flash_cue_dialog(ui.ctx(), &mut actions);
        self.preset_manager(ui.ctx());
        self.quick_export_popup(ui.ctx());
        self.caption_export_dialog(ui.ctx());
        self.preferences_window(ui.ctx());
        self.shortcuts_window(ui.ctx());
        self.recovery_dialog(ui.ctx());
        self.voice_over_dialog(ui.ctx());
        self.voice_over_overlay(ui.ctx());

        // 타임라인이 받지 않은 파일은 프로젝트로 가져온다.
        if !self.dropped_files().is_empty() && !actions.iter().any(|a| matches!(a, Action::DropFiles(_))) {
            actions.push(Action::DropFiles(None));
        }
        for action in actions {
            self.apply(action);
        }
        if self.boxed_selection != self.project.selection() {
            self.boxed_selection = self.project.selection().to_vec();
            self.box_selected_clip();
        }
        self.follow_playhead();
        self.sync_persistence();
        project_panel::drag_ghost(self, ui.ctx());
        self.file_hover(ui.ctx());
        effects_panel::drag_ghost(self, ui.ctx());
        templates::drag_ghost(self, ui.ctx());
        #[cfg(target_os = "macos")]
        if let Some(mut menu) = self.native_menu.take() {
            let recent = self.recent_names();
            let workspaces = self.layout.user_workspaces();
            // 키보드 단축키 창이 열려 있으면 단축키를 떼어 ⌘ 조합도 창이 받게 한다.
            let editing = self.shortcut_editor.is_some();
            menu.update(&menu::MenuState {
                enabled: &|command| self.enabled(command),
                checked: &|command| self.checked(command),
                shortcut: &|command| if editing { None } else { self.keymap.first(command) },
                recent: &recent,
                workspaces: &workspaces,
            });
            self.native_menu = Some(menu);
        }
    }

    /// 창을 닫을 때 진행 중인 작업을 취소하고 이 앱이 띄운 프로세스를 정리한다.
    fn on_exit(&mut self) {
        if let Some(import) = self.importing.take() {
            // ffprobe가 종료·회수될 때까지 기다린다(수 밀리초).
            import.cancel.store(true, Ordering::Release);
            let _ = import.thread.join();
        }
        for check in [self.update_check.take(), self.manual_update_check.take()]
            .into_iter()
            .flatten()
        {
            // 응답을 기다리는 curl이 있으면 종료·회수되고, 다음 확인을 기다리던 스레드는 깨어나 끝난다.
            check.cancel.store(true, Ordering::Release);
            check.thread.thread().unpark();
            let _ = check.thread.join();
        }
        if let Some(Updating::Running { cancel, thread, .. }) = self.updating.take() {
            // 받던 curl이나 풀던 도구를 종료·회수한다.
            cancel.store(true, Ordering::Release);
            let _ = thread.join();
        }
        self.stop_extraction();
        self.stop_audio_sync();
        self.stop_scene_detection();
        self.stop_ai();
        self.stop_youtube();
        self.stop_ingest();
        self.stop_link_media();
        self.stop_normalize_mix();
        self.stop_proxies();
        self.stop_render_files();
        self.stop_project_manager();
        self.stop_interchange_export();
        self.stop_remix();
        self.stop_frame_export();
        // 분석 중이면 그만둔다(플레이어가 끝나기를 기다리지 않게).
        katarina_media::analysis::cancel();
        self.export = None;
        self.queue = Default::default();
        self.player = None;
        self.source = None;
        // 저장하지 않은 변경이 없으면 복구 사본 폴더를 지운다.
        self.close_persistence();
    }
}

/// 동영상 폴더(macOS `~/Movies`, Windows `~/Videos`). 없으면 홈 폴더.
fn movies_folder() -> Option<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)?;
    let movies = home.join(if cfg!(windows) { "Videos" } else { "Movies" });
    Some(if movies.is_dir() { movies } else { home })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_original_opens_only_media_files_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let (clip, script) = (dir.path().join("a&calc&.MP4"), dir.path().join("run.command"));
        std::fs::write(&clip, b"").unwrap();
        std::fs::write(&script, b"").unwrap();
        assert!(openable(&clip));
        assert!(!openable(&script));
        assert!(!openable(&dir.path().join("gone.mp4")));
        assert!(!openable(dir.path()));
    }

    #[test]
    fn shortcuts_with_more_modifiers_win() {
        let mut events = vec![Event::Key {
            key: Key::ArrowLeft,
            physical_key: Some(Key::ArrowLeft),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::SHIFT,
        }];
        assert!(
            !consume(&mut events, Modifiers::NONE, Key::ArrowLeft, false),
            "← does not take Shift+←"
        );
        assert!(consume(&mut events, Modifiers::SHIFT, Key::ArrowLeft, false));
        assert!(events.is_empty());
    }

    fn press(key: Key, modifiers: Modifiers, repeat: bool) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat,
            modifiers,
        }
    }

    #[test]
    fn an_extra_control_key_does_not_run_a_command_shortcut() {
        // macOS에서 ⌃⌘N은 ⌘N(새 시퀀스)이 아니다.
        let mac_cmd = Modifiers {
            mac_cmd: true,
            command: true,
            ..Modifiers::NONE
        };
        let mac_ctrl_cmd = Modifiers { ctrl: true, ..mac_cmd };
        let mut events = vec![press(Key::N, mac_ctrl_cmd, false)];
        assert!(!consume(&mut events, Modifiers::COMMAND, Key::N, false));
        assert_eq!(events.len(), 1, "the key is left for other shortcuts");
        let mut events = vec![press(Key::N, mac_cmd, false)];
        assert!(consume(&mut events, Modifiers::COMMAND, Key::N, false));
        // Windows·Linux의 Ctrl은 ⌘와 같다.
        let ctrl = Modifiers {
            ctrl: true,
            command: true,
            ..Modifiers::NONE
        };
        let mut events = vec![press(Key::N, ctrl, false)];
        assert!(consume(&mut events, Modifiers::COMMAND, Key::N, false));
    }

    #[test]
    fn held_transport_keys_act_once_and_other_keys_repeat() {
        // 누르고 있는 Space: 처음 한 번만 재생/정지, 되풀이는 삼킨다.
        let mut events = vec![press(Key::Space, Modifiers::NONE, false)];
        assert!(consume(&mut events, Modifiers::NONE, Key::Space, true));
        let mut events = vec![press(Key::Space, Modifiers::NONE, true)];
        assert!(!consume(&mut events, Modifiers::NONE, Key::Space, true));
        assert!(events.is_empty(), "the repeat is swallowed");
        // 누르고 있는 →는 계속 한 프레임씩 간다.
        let mut events = vec![press(Key::ArrowRight, Modifiers::NONE, true)];
        assert!(consume(&mut events, Modifiers::NONE, Key::ArrowRight, false));
    }
}
