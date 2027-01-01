//! 미디어 브라우저 패널(FilmCraft `crates/engine/src/media_browser.rs`, `crates/ui-egui/src/panels/media_browser.rs`).
//!
//! 왼쪽은 즐겨찾기·로컬 드라이브·최근 디렉터리, 오른쪽은 폴더의 하위 폴더와 가져올 수 있는 파일 목록(이름, 프레임
//! 속도, 미디어 지속 시간, 비디오 정보, 크기)이다. 위쪽 줄은 뒤로·앞으로·한 단계 위로·새로 고침, 경로 칸(Enter로
//! 이동), 표시할 파일 형식이다.
//!
//! - 폴더를 두 번 누르면 들어가고, 파일을 두 번 누르면 소스 모니터에서 연다(프로젝트에 없으면 먼저 가져온다).
//! - 가져오기(오른쪽 단추, 파일 ▸ 미디어 브라우저에서 가져오기): 고른 파일은 프로젝트 맨 위에, 고른 폴더는 그
//!   이름의 빈(하위 폴더는 그 안의 빈)으로 한 번에 가져온다. 자막과 타임라인 문서는 하나씩 가져오기와 같은 길이다.
//! - 즐겨찾기, 최근 디렉터리(10개), 마지막 폴더, 표시할 파일 형식은 설정에 남는다.
//! - 파일 정보는 작업 스레드(넷까지)에서 읽고 기억한다.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Align2, Rect, RichText, Sense, Ui, pos2, vec2};
use katarina_core::exchange::Format;
use katarina_core::image_sequence::STILL_EXTENSIONS;
use katarina_core::{AssetId, EditCommand, ImportFolder, MediaInfo};
use katarina_i18n::{t, t_dyn, tf, tn};
use katarina_media::FfmpegTools;

use super::timeline_import::Binary;
use super::{IMPORT_EXTENSIONS, Imported, KatarinaApp, MessageKind};
use crate::icons::{self, Icon};
use crate::theme;

/// 가져오기 대화상자의 소리 파일(그 밖의 [`IMPORT_EXTENSIONS`]는 영상·사진·자막이다).
const AUDIO_EXTENSIONS: &[&str] = &["wav", "mp3", "flac", "m4a", "aif", "aiff", "ogg", "oga", "opus"];
/// 기억하는 최근 디렉터리 수.
const RECENT_MAX: usize = 10;
/// 폴더 하나를 가져올 때 들어가는 폴더 수와 깊이(바로 가기가 고리를 만들 수 있다).
const FOLDER_IMPORT_MAX_FOLDERS: usize = 4096;
const FOLDER_IMPORT_MAX_DEPTH: usize = 32;
/// 동시에 파일 정보를 읽는 작업 스레드 수.
const PROBE_THREADS: usize = 4;
/// 왼쪽 목록의 너비.
const TREE_WIDTH: f32 = 170.0;
const ROW_H: f32 = 22.0;
/// 이름 칸의 가장 좁은 너비.
const NAME_MIN: f32 = 140.0;

/// 표시할 파일 형식(FilmCraft의 `FILE_TYPES`): 설정 값과 이름.
const FILE_TYPES: [(&str, &str); 6] = [
    ("", tn!("지원하는 모든 파일")),
    ("video", tn!("비디오 파일")),
    ("audio", tn!("오디오 파일")),
    ("image", tn!("스틸 이미지")),
    ("project", tn!("프로젝트 및 교환 파일")),
    ("caption", tn!("자막")),
];

/// 목록의 칸(FilmCraft의 기본 칸): 이름과 너비.
const COLUMNS: [(&str, f32); 5] = [
    (tn!("이름"), 0.0),
    (tn!("프레임 속도"), 80.0),
    (tn!("미디어 지속 시간"), 110.0),
    (tn!("비디오 정보"), 90.0),
    (tn!("크기"), 70.0),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Folder,
    Video,
    Audio,
    Image,
    Project,
    Caption,
}

impl Kind {
    fn key(self) -> &'static str {
        match self {
            Kind::Folder => "folder",
            Kind::Video => "video",
            Kind::Audio => "audio",
            Kind::Image => "image",
            Kind::Project => "project",
            Kind::Caption => "caption",
        }
    }

    /// 파일 정보를 읽는 종류(영상·소리·사진).
    fn media(self) -> bool {
        matches!(self, Kind::Video | Kind::Audio | Kind::Image)
    }
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// 미디어 브라우저가 보이는 파일의 종류. 보이지 않는 파일이면 `None`.
fn kind_of(path: &Path) -> Option<Kind> {
    let ext = extension(path);
    let ext = ext.as_str();
    if STILL_EXTENSIONS.contains(&ext) {
        Some(Kind::Image)
    } else if AUDIO_EXTENSIONS.contains(&ext) {
        Some(Kind::Audio)
    } else if ext == "srt" {
        Some(Kind::Caption)
    } else if Format::of(path).is_some() || Binary::of(path).is_some() {
        Some(Kind::Project)
    } else if IMPORT_EXTENSIONS.contains(&ext) {
        Some(Kind::Video)
    } else {
        None
    }
}

/// 표시할 파일 형식(`filter`: 종류 이름이나 확장자, 비면 모두)을 지나는지.
fn passes(filter: &str, kind: Kind, path: &Path) -> bool {
    match filter {
        "" => true,
        "video" | "audio" | "image" | "project" | "caption" => kind.key() == filter,
        ext => extension(path) == ext,
    }
}

/// 표시할 파일 형식 메뉴의 확장자들.
fn extensions() -> Vec<&'static str> {
    IMPORT_EXTENSIONS
        .iter()
        .copied()
        .chain(Format::ALL.map(Format::extension))
        .chain(Binary::ALL.map(Binary::extension))
        .collect()
}

/// 목록의 한 줄.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    name: String,
    path: PathBuf,
    kind: Kind,
    size: Option<u64>,
}

/// 폴더의 하위 폴더(먼저)와 보이는 파일, 이름 순(대소문자 무시). 숨김 파일은 뺀다.
fn list(dir: &Path, filter: &str) -> std::io::Result<Vec<Entry>> {
    let mut out: Vec<Entry> = std::fs::read_dir(dir)?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            let path = e.path();
            if path.is_dir() {
                return Some(Entry {
                    name,
                    path,
                    kind: Kind::Folder,
                    size: None,
                });
            }
            let kind = kind_of(&path).filter(|k| passes(filter, *k, &path))?;
            let size = e.metadata().ok().map(|m| m.len());
            Some(Entry { name, path, kind, size })
        })
        .collect();
    out.sort_by(|a, b| {
        (b.kind == Kind::Folder)
            .cmp(&(a.kind == Kind::Folder))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(out)
}

/// 로컬 드라이브(FilmCraft `std_volumes`): macOS는 `/Volumes`, Windows는 있는 드라이브 문자, 그 밖은 `/`.
fn volumes() -> Vec<(String, PathBuf)> {
    if cfg!(windows) {
        return ('A'..='Z')
            .map(|l| (format!("({l}:)"), PathBuf::from(format!("{l}:\\"))))
            .filter(|(_, p)| p.exists())
            .collect();
    }
    if cfg!(target_os = "macos") {
        let mut found: Vec<(String, PathBuf)> = std::fs::read_dir("/Volumes")
            .map(|d| {
                d.flatten()
                    .filter(|e| e.path().is_dir())
                    .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
                    .collect()
            })
            .unwrap_or_default();
        found.sort();
        if !found.is_empty() {
            return found;
        }
    }
    vec![("/".into(), PathBuf::from("/"))]
}

/// 사용자의 홈 폴더. Windows는 `USERPROFILE`을 먼저 본다(Git Bash의 `HOME`은 `/c/Users/…`다).
fn home_dir() -> Option<PathBuf> {
    let vars = if cfg!(windows) {
        ["USERPROFILE", "HOME"]
    } else {
        ["HOME", "USERPROFILE"]
    };
    vars.iter()
        .find_map(|v| std::env::var_os(v).filter(|h| !h.is_empty()))
        .map(PathBuf::from)
}

fn base_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.to_string_lossy().into_owned(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn format_size(b: u64) -> String {
    match b {
        b if b >= 1 << 30 => format!("{:.2} GB", b as f64 / (1u64 << 30) as f64),
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
        b if b >= 1 << 10 => format!("{:.0} KB", b as f64 / 1024.0),
        b => format!("{b} B"),
    }
}

/// 한 칸의 글(파일 정보가 아직 없으면 빈칸).
fn column_text(e: &Entry, column: usize, info: Option<&MediaInfo>) -> String {
    match column {
        0 => e.name.clone(),
        1 => info
            .filter(|i| e.kind == Kind::Video && i.video.is_some())
            .map(|i| crate::text::frame_rate(i.frame_rate))
            .unwrap_or_default(),
        2 => info
            .filter(|_| e.kind != Kind::Image)
            .map(|i| crate::text::smpte(i.frame_count, i.frame_rate))
            .unwrap_or_default(),
        3 => info
            .and_then(|i| i.video.as_ref())
            .map(|v| format!("{} x {}", v.width, v.height))
            .unwrap_or_default(),
        4 => e.size.map(format_size).unwrap_or_default(),
        _ => String::new(),
    }
}

/// 가져올 폴더 트리를 짠다(파일 정보는 아직 읽지 않는다). 보이는 파일이 없으면 `None`.
struct Folder {
    name: String,
    files: Vec<PathBuf>,
    subs: Vec<Folder>,
}

fn walk(dir: &Path, depth: usize, budget: &mut usize, errors: &mut Vec<String>) -> Option<Folder> {
    *budget = budget.checked_sub(1)?;
    let entries = match list(dir, "") {
        Ok(entries) => entries,
        Err(e) => {
            errors.push(format!("{}: {e}", dir.display()));
            return None;
        }
    };
    let mut folder = Folder {
        name: base_name(dir),
        files: Vec::new(),
        subs: Vec::new(),
    };
    for e in entries {
        if e.kind == Kind::Folder {
            if depth < FOLDER_IMPORT_MAX_DEPTH
                && let Some(sub) = walk(&e.path, depth + 1, budget, errors)
            {
                folder.subs.push(sub);
            }
        } else if e.kind.media() {
            folder.files.push(e.path);
        }
    }
    (!folder.files.is_empty() || !folder.subs.is_empty()).then_some(folder)
}

/// 가져오기 작업의 결과: 파일·폴더와 읽지 못한 것.
pub(super) struct Batch {
    files: Vec<MediaInfo>,
    folders: Vec<ImportFolder>,
    errors: Vec<String>,
}

/// 작업 스레드: 폴더를 훑고 파일마다 정보를 읽는다. 취소하면 `None`.
fn read_batch(tools: &FfmpegTools, paths: &[PathBuf], cancel: &AtomicBool) -> Option<Batch> {
    let mut reader = Reader {
        tools,
        cancel,
        errors: Vec::new(),
    };
    let mut budget = FOLDER_IMPORT_MAX_FOLDERS;
    let mut files = Vec::new();
    let mut folders = Vec::new();
    for path in paths {
        if path.is_dir() {
            match walk(path, 0, &mut budget, &mut reader.errors) {
                Some(folder) => folders.push(reader.folder(folder)?),
                None => reader
                    .errors
                    .push(tf!("{name}: 가져올 미디어 파일이 없습니다.", name = base_name(path))),
            }
        } else if kind_of(path).is_some_and(Kind::media) {
            files.extend(reader.probe(path)?);
        }
    }
    Some(Batch {
        files,
        folders,
        errors: reader.errors,
    })
}

/// 자막이나 타임라인 문서인지(하나씩만 가져온다).
pub(super) fn is_document(path: &Path) -> bool {
    !path.is_dir() && matches!(kind_of(path), Some(Kind::Caption | Kind::Project))
}

/// 작업 스레드: 창에 놓은 파일과 폴더를 읽는다. [`read_batch`]가 건너뛰는 파일도 알린다. 취소하면 `None`.
pub(super) fn read_dropped(tools: &FfmpegTools, paths: &[PathBuf], cancel: &AtomicBool) -> Option<Batch> {
    let mut batch = read_batch(tools, paths, cancel)?;
    for path in paths.iter().filter(|p| !p.is_dir()) {
        let name = base_name(path);
        match kind_of(path) {
            Some(kind) if kind.media() => {}
            Some(_) => batch
                .errors
                .push(tf!("{name}: 자막과 타임라인 문서는 하나씩 가져오세요.", name)),
            None => batch.errors.push(tf!("{name}: 가져올 수 없는 형식입니다.", name)),
        }
    }
    Some(batch)
}

/// 가져올 파일의 정보를 읽는다. 읽지 못한 파일은 `errors`에 남긴다.
struct Reader<'a> {
    tools: &'a FfmpegTools,
    cancel: &'a AtomicBool,
    errors: Vec<String>,
}

impl Reader<'_> {
    /// 파일의 정보(읽지 못하면 `Some(None)`). 취소되면 `None`.
    fn probe(&mut self, path: &Path) -> Option<Option<MediaInfo>> {
        match katarina_media::probe_cancellable(self.tools, path, self.cancel) {
            Ok(info) => Some(Some(info)),
            Err(katarina_media::ProbeError::Cancelled) => None,
            Err(error) => {
                self.errors
                    .push(format!("{}: {}", base_name(path), crate::text::probe_error(&error)));
                Some(None)
            }
        }
    }

    /// 폴더 트리의 파일을 모두 읽는다. 취소되면 `None`.
    fn folder(&mut self, folder: Folder) -> Option<ImportFolder> {
        let mut media = Vec::new();
        for file in folder.files {
            media.extend(self.probe(&file)?);
        }
        let mut folders = Vec::new();
        for sub in folder.subs {
            folders.push(self.folder(sub)?);
        }
        Some(ImportFolder {
            name: folder.name,
            media,
            folders,
        })
    }
}

/// 작업 스레드가 다 읽은 파일 정보.
type Probed = Arc<Mutex<Vec<(PathBuf, Option<MediaInfo>)>>>;

#[derive(Default)]
pub(super) struct MediaBrowser {
    /// 보는 폴더(처음 그릴 때 마지막 폴더나 홈으로 정한다).
    dir: Option<PathBuf>,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    /// 보는 폴더의 목록(폴더·형식과 함께, 바뀌면 다시 읽는다).
    listed: Option<(PathBuf, String, Result<Vec<Entry>, String>)>,
    selection: Vec<PathBuf>,
    /// ⇧로 고를 때의 기준 줄.
    anchor: Option<usize>,
    /// 고치고 있는 경로 칸.
    path_edit: Option<String>,
    /// 읽은 파일 정보(읽지 못한 파일은 `None`).
    probes: HashMap<PathBuf, Option<MediaInfo>>,
    probing: HashSet<PathBuf>,
    results: Probed,
}

/// 패널에서 누른 것(그린 뒤에 한다).
enum Do {
    Go(PathBuf),
    Back,
    Forward,
    Up,
    Refresh,
    Filter(String),
    Choose(usize, bool, bool),
    Open(usize),
    Import,
    OpenInSource,
    Favorite(PathBuf, bool),
    ClearRecent,
    Reveal(PathBuf),
    /// 수집을 켜거나 끈다(프로젝트 설정 ▸ 수집 설정).
    Ingest(bool),
    IngestSettings,
}

impl MediaBrowser {
    fn entries(&self) -> &[Entry] {
        match &self.listed {
            Some((_, _, Ok(entries))) => entries,
            _ => &[],
        }
    }

    /// 다 읽은 파일 정보를 받고, 보이는 파일 가운데 아직 모르는 것을 읽기 시작한다.
    fn pump_probes(&mut self, tools: Option<&FfmpegTools>, ctx: &egui::Context) {
        let done = std::mem::take(&mut *self.results.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        for (path, info) in done {
            self.probing.remove(&path);
            self.probes.insert(path, info);
        }
        let Some(tools) = tools else { return };
        let wanted: Vec<PathBuf> = self
            .entries()
            .iter()
            .filter(|e| e.kind.media() && !self.probes.contains_key(&e.path) && !self.probing.contains(&e.path))
            .map(|e| e.path.clone())
            .take(PROBE_THREADS.saturating_sub(self.probing.len()))
            .collect();
        for path in wanted {
            let (tools, results, ctx, key) = (tools.clone(), self.results.clone(), ctx.clone(), path.clone());
            let spawned = std::thread::Builder::new()
                .name("katarina-browser-probe".into())
                .spawn(move || {
                    let info = katarina_media::probe(&tools, &key).ok();
                    results
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push((key, info));
                    ctx.request_repaint();
                });
            if spawned.is_ok() {
                self.probing.insert(path);
            }
        }
    }
}

impl KatarinaApp {
    /// 미디어 브라우저가 보는 폴더(테스트가 쓴다).
    pub fn media_browser_dir(&self) -> Option<&Path> {
        self.media_browser.dir.as_deref()
    }

    /// 미디어 브라우저에서 고른 것(테스트가 쓴다).
    pub fn media_browser_selection(&self) -> &[PathBuf] {
        &self.media_browser.selection
    }

    /// 파일 ▸ 미디어 브라우저에서 가져오기: 고른 것이 있고 가져오는 중이 아닐 때.
    pub(super) fn can_import_from_browser(&self) -> bool {
        self.can_import() && !self.media_browser.selection.is_empty()
    }

    /// 폴더로 간다(`history`면 뒤로 가기에 남긴다). 최근 디렉터리와 마지막 폴더를 설정에 남긴다.
    fn browse_to(&mut self, dir: PathBuf, history: bool) {
        let browser = &mut self.media_browser;
        if browser.dir.as_ref() == Some(&dir) {
            return;
        }
        if history && let Some(old) = browser.dir.take() {
            browser.back.push(old);
            browser.forward.clear();
        }
        browser.dir = Some(dir.clone());
        browser.selection.clear();
        browser.anchor = None;
        browser.path_edit = None;
        let prefs = &mut self.prefs.media_browser;
        prefs.recent.retain(|d| *d != dir);
        prefs.recent.insert(0, dir.clone());
        prefs.recent.truncate(RECENT_MAX);
        prefs.last_dir = Some(dir);
        self.save_prefs();
    }

    /// 고른 것을 가져온다: 자막·타임라인 문서 하나는 가져오기와 같은 길, 그 밖은 한 번에.
    pub(super) fn import_from_browser(&mut self) {
        if !self.can_import_from_browser() {
            return;
        }
        let paths = self.media_browser.selection.clone();
        if let [one] = paths.as_slice()
            && matches!(kind_of(one), Some(Kind::Caption | Kind::Project))
        {
            self.import_path(one.clone());
            return;
        }
        self.pause();
        self.spawn_import(move |tools, cancel| read_batch(tools, &paths, cancel).map(Imported::Batch));
    }

    /// 다 읽은 가져오기를 한 번의 편집으로 프로젝트에 넣는다. 모두 가져왔으면 `done`을 알린다. 가져온 항목을 돌려준다.
    pub(super) fn finish_batch(&mut self, batch: Batch, done: &str) -> Vec<AssetId> {
        let Batch { files, folders, errors } = batch;
        let count = files.len() + folders.len();
        let mut imported = Vec::new();
        if count > 0 {
            let had_sequence = self.project.sequence().is_some();
            let known = self.project.assets().len();
            if self.applied(EditCommand::ImportMedia { files, folders }, false) {
                imported = self.project.assets()[known..].iter().map(|a| a.id).collect();
                self.queue_auto_transcription(&imported);
                self.ingest(&imported);
                self.mode = super::Mode::Edit;
                if !had_sequence {
                    self.timeline.fit();
                }
                self.sync_player();
            }
        }
        match (count, errors.is_empty()) {
            (0, _) => self.say(
                MessageKind::Error,
                tf!("가져올 미디어가 없습니다. {errors}", errors = errors.join(" ")),
            ),
            (_, true) => self.say(MessageKind::Success, done),
            (_, false) => self.say(
                MessageKind::Info,
                tf!(
                    "가져왔습니다. 일부는 읽지 못했습니다: {errors}",
                    errors = errors.join(" ")
                ),
            ),
        }
        imported
    }

    /// 소스 모니터에서 열기: 프로젝트에 있으면 그 항목을, 없으면 가져와서 연다.
    fn open_from_browser(&mut self, path: PathBuf) {
        let known = self
            .project
            .assets()
            .iter()
            .find(|a| a.info.path == path && a.subclip.is_none() && a.info.image_sequence.is_none())
            .map(|a| a.id);
        match known {
            Some(asset) => self.open_source(asset, 0),
            None if self.can_import() => {
                self.pause();
                self.spawn_import(move |tools, cancel| {
                    Some(Imported::OpenInSource(katarina_media::probe_cancellable(
                        tools, &path, cancel,
                    )))
                });
            }
            None => {}
        }
    }

    /// 소스 모니터에서 열려고 가져온 파일.
    pub(super) fn finish_open_in_source(&mut self, info: MediaInfo) {
        self.add_media(info);
        if let Some(asset) = self.project.assets().last().map(|a| a.id) {
            self.open_source(asset, 0);
        }
    }
}

/// 패널을 그린다.
pub(super) fn show(app: &mut KatarinaApp, ui: &mut Ui) {
    if app.media_browser.dir.is_none() {
        let start = app
            .prefs
            .media_browser
            .last_dir
            .clone()
            .filter(|d| d.is_dir())
            .or_else(home_dir)
            .or_else(|| volumes().into_iter().next().map(|(_, p)| p));
        app.media_browser.dir = start;
    }
    let filter = app.prefs.media_browser.file_types.clone();
    let browser = &mut app.media_browser;
    if let Some(dir) = browser.dir.clone()
        && browser
            .listed
            .as_ref()
            .is_none_or(|(d, f, _)| *d != dir || *f != filter)
    {
        let entries = list(&dir, &filter).map_err(|e| e.to_string());
        browser.listed = Some((dir, filter.clone(), entries));
    }
    let ctx = app.ctx.clone();
    app.media_browser.pump_probes(app.tools.as_ref().ok(), &ctx);

    let mut todo = Vec::new();
    let rect = ui.max_rect().shrink(6.0);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let ui = &mut child;
    toolbar(app, ui, &mut todo);
    // 둘째 줄: 수집과 수집 설정 열기(FilmCraft와 같다).
    ui.horizontal(|ui| {
        let mut on = app.project.settings().ingest.enabled;
        if ui.checkbox(&mut on, t!("수집")).changed() {
            todo.push(Do::Ingest(on));
        }
        let gear = ui
            .add(egui::Button::new(RichText::new("⚙").size(12.0)).frame(false))
            .on_hover_text(t!("수집 설정 열기"));
        gear.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, t!("수집 설정 열기")));
        if gear.clicked() {
            todo.push(Do::IngestSettings);
        }
    });
    ui.add_space(4.0);
    let body = ui.available_rect_before_wrap();
    let tree = Rect::from_min_size(body.min, vec2(TREE_WIDTH.min(body.width() * 0.3), body.height()));
    let files = Rect::from_min_max(pos2(tree.right() + 6.0, body.top()), body.max);
    let mut left = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(tree)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    places(app, &mut left, &mut todo);
    let mut right = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(files)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    file_list(app, &mut right, &mut todo);
    ui.allocate_rect(body, Sense::hover());

    for action in todo {
        run(app, action);
    }
}

fn run(app: &mut KatarinaApp, action: Do) {
    match action {
        Do::Ingest(on) => {
            let mut settings = app.project.settings().clone();
            settings.ingest.enabled = on;
            app.edit(katarina_core::EditCommand::SetProjectSettings {
                settings: Box::new(settings),
            });
        }
        Do::IngestSettings => app.open_project_settings(super::project_settings::Tab::Ingest),
        Do::Go(dir) => app.browse_to(dir, true),
        Do::Back => {
            if let Some(dir) = app.media_browser.back.pop() {
                if let Some(now) = app.media_browser.dir.take() {
                    app.media_browser.forward.push(now);
                }
                app.browse_to(dir, false);
            }
        }
        Do::Forward => {
            if let Some(dir) = app.media_browser.forward.pop() {
                if let Some(now) = app.media_browser.dir.take() {
                    app.media_browser.back.push(now);
                }
                app.browse_to(dir, false);
            }
        }
        Do::Up => {
            if let Some(parent) = app.media_browser.dir.as_deref().and_then(Path::parent) {
                app.browse_to(parent.to_path_buf(), true);
            }
        }
        Do::Refresh => {
            app.media_browser.listed = None;
            app.media_browser.probes.clear();
        }
        Do::Filter(filter) => {
            app.prefs.media_browser.file_types = filter;
            app.save_prefs();
        }
        Do::Choose(i, toggle, range) => {
            let browser = &mut app.media_browser;
            let entries = browser.entries();
            let Some(path) = entries.get(i).map(|e| e.path.clone()) else {
                return;
            };
            if range && let Some(anchor) = browser.anchor {
                let (a, b) = (anchor.min(i), anchor.max(i));
                let picked: Vec<PathBuf> = entries[a..=b].iter().map(|e| e.path.clone()).collect();
                browser.selection = picked;
            } else if toggle {
                if let Some(at) = browser.selection.iter().position(|p| *p == path) {
                    browser.selection.remove(at);
                } else {
                    browser.selection.push(path);
                }
                browser.anchor = Some(i);
            } else {
                browser.selection = vec![path];
                browser.anchor = Some(i);
            }
        }
        Do::Open(i) => {
            let Some(entry) = app.media_browser.entries().get(i).cloned() else {
                return;
            };
            if entry.kind == Kind::Folder {
                app.browse_to(entry.path, true);
            } else if entry.kind.media() {
                app.open_from_browser(entry.path);
            } else {
                app.media_browser.selection = vec![entry.path];
                app.import_from_browser();
            }
        }
        Do::Import => app.import_from_browser(),
        Do::OpenInSource => {
            if let Some(path) = app
                .media_browser
                .selection
                .iter()
                .find(|p| kind_of(p).is_some_and(Kind::media))
                .cloned()
            {
                app.open_from_browser(path);
            }
        }
        Do::Favorite(dir, add) => {
            let favorites = &mut app.prefs.media_browser.favorites;
            favorites.retain(|d| *d != dir);
            if add {
                favorites.push(dir);
            }
            app.save_prefs();
        }
        Do::ClearRecent => {
            app.prefs.media_browser.recent.clear();
            app.save_prefs();
        }
        Do::Reveal(path) => super::project_panel::reveal(&path),
    }
}

/// 위쪽 줄: 뒤로·앞으로·한 단계 위로·새로 고침, 경로 칸, 표시할 파일 형식.
fn toolbar(app: &mut KatarinaApp, ui: &mut Ui, todo: &mut Vec<Do>) {
    let browser = &mut app.media_browser;
    ui.horizontal(|ui| {
        let has_parent = browser.dir.as_deref().and_then(Path::parent).is_some();
        for (label, tip, enabled, action) in [
            ("←", t!("뒤로"), !browser.back.is_empty(), Do::Back),
            ("→", t!("앞으로"), !browser.forward.is_empty(), Do::Forward),
            ("↑", t!("한 단계 위로"), has_parent, Do::Up),
            ("⟳", t!("새로 고침"), browser.dir.is_some(), Do::Refresh),
        ] {
            let button = ui.add_enabled(enabled, egui::Button::new(label).small());
            button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
            if button.on_hover_text(tip).clicked() {
                todo.push(action);
            }
        }
        let shown = browser
            .dir
            .as_ref()
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut text = browser.path_edit.clone().unwrap_or(shown);
        let width = (ui.available_width() - 170.0).max(80.0);
        let field = ui.add(egui::TextEdit::singleline(&mut text).desired_width(width));
        field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("경로")));
        if field.changed() {
            browser.path_edit = Some(text.clone());
        }
        if field.lost_focus() {
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                let dir = PathBuf::from(text.trim());
                if dir.is_dir() {
                    todo.push(Do::Go(dir));
                }
            }
            browser.path_edit = None;
        }
        let filter = app.prefs.media_browser.file_types.clone();
        let label = FILE_TYPES
            .iter()
            .find(|(key, _)| *key == filter)
            .map_or_else(|| format!(".{filter}"), |(_, name)| t_dyn(name).to_string());
        let combo = egui::ComboBox::from_id_salt("media-browser-types")
            .selected_text(label)
            .width(150.0)
            .show_ui(ui, |ui| {
                for (key, name) in FILE_TYPES {
                    if ui.selectable_label(filter == key, t_dyn(name)).clicked() {
                        todo.push(Do::Filter(key.to_string()));
                    }
                }
                ui.separator();
                for ext in extensions() {
                    if ui.selectable_label(filter == ext, format!(".{ext}")).clicked() {
                        todo.push(Do::Filter(ext.to_string()));
                    }
                }
            });
        combo
            .response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("표시할 파일 형식")));
    });
}

/// 왼쪽: 즐겨찾기, 로컬 드라이브, 최근 디렉터리.
fn places(app: &KatarinaApp, ui: &mut Ui, todo: &mut Vec<Do>) {
    let prefs = &app.prefs.media_browser;
    let current = app.media_browser.dir.as_deref();
    egui::ScrollArea::vertical()
        .id_salt("media-browser-places")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let favorites = &prefs.favorites;
            let place = |ui: &mut Ui, todo: &mut Vec<Do>, name: String, path: &Path| {
                let row = ui.selectable_label(current == Some(path), name);
                if row.clicked() {
                    todo.push(Do::Go(path.to_path_buf()));
                }
                let favorite = favorites.iter().any(|d| d == path);
                row.context_menu(|ui| {
                    theme::menu_style(ui.style_mut());
                    let label = if favorite {
                        t!("즐겨찾기에서 제거")
                    } else {
                        t!("즐겨찾기에 추가")
                    };
                    if ui.button(label).clicked() {
                        todo.push(Do::Favorite(path.to_path_buf(), !favorite));
                        ui.close();
                    }
                });
            };
            heading(ui, t!("즐겨찾기"));
            for dir in favorites {
                place(ui, todo, base_name(dir), dir);
            }
            if let Some(home) = home_dir() {
                place(ui, todo, t!("홈").into(), &home);
            }
            heading(ui, t!("로컬 드라이브"));
            for (name, path) in volumes() {
                place(ui, todo, name, &path);
            }
            let recent = heading(ui, t!("최근 디렉터리"));
            recent.context_menu(|ui| {
                theme::menu_style(ui.style_mut());
                if ui.button(t!("최근 디렉터리 지우기")).clicked() {
                    todo.push(Do::ClearRecent);
                    ui.close();
                }
            });
            for dir in &prefs.recent {
                place(ui, todo, base_name(dir), dir);
            }
        });
}

fn heading(ui: &mut Ui, text: &str) -> egui::Response {
    ui.add_space(4.0);
    let response =
        ui.add(egui::Label::new(RichText::new(text).size(11.0).color(theme::text_dim())).sense(Sense::click()));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    response
}

/// 오른쪽: 칸 이름 줄과 목록.
fn file_list(app: &KatarinaApp, ui: &mut Ui, todo: &mut Vec<Do>) {
    let browser = &app.media_browser;
    let entries = match &browser.listed {
        Some((_, _, Ok(entries))) => entries.as_slice(),
        Some((_, _, Err(error))) => {
            ui.label(RichText::new(tf!("폴더를 읽을 수 없습니다: {error}", error)).color(theme::text_dim()));
            return;
        }
        None => &[],
    };
    let width = ui.available_width();
    // 이름 칸이 좁아지지 않게 들어가지 않는 칸은 오른쪽부터 뺀다.
    let mut shown = COLUMNS.len();
    while shown > 1 && width - COLUMNS[1..shown].iter().map(|c| c.1).sum::<f32>() < NAME_MIN {
        shown -= 1;
    }
    let name_width = width - COLUMNS[1..shown].iter().map(|c| c.1).sum::<f32>();
    let widths: Vec<f32> = std::iter::once(name_width)
        .chain(COLUMNS[1..shown].iter().map(|c| c.1))
        .collect();
    let (header, _) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::hover());
    let painter = ui.painter_at(header);
    let mut x = header.left() + 4.0;
    for (i, (name, _)) in COLUMNS[..shown].iter().enumerate() {
        painter.text(
            pos2(x + if i == 0 { 20.0 } else { 0.0 }, header.center().y),
            Align2::LEFT_CENTER,
            t_dyn(name),
            theme::ui(11.0),
            theme::text_dim(),
        );
        x += widths[i];
    }
    if entries.is_empty() {
        ui.label(RichText::new(t!("표시할 파일이 없습니다.")).color(theme::text_dim()));
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("media-browser-files")
        .auto_shrink([false, false])
        .show_rows(ui, ROW_H, entries.len(), |ui, rows| {
            for i in rows {
                let entry = &entries[i];
                let selected = browser.selection.contains(&entry.path);
                let (row, response) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
                response.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, &entry.name));
                let painter = ui.painter_at(row);
                if selected {
                    painter.rect_filled(row, 3.0, theme::accent().gamma_multiply(0.45));
                } else if response.hovered() {
                    painter.rect_filled(row, 3.0, theme::hover());
                }
                let icon = Rect::from_center_size(pos2(row.left() + 12.0, row.center().y), vec2(14.0, 14.0));
                match entry.kind {
                    Kind::Folder => icons::paint(&painter, icon, Icon::Folder, theme::text_dim()),
                    Kind::Audio => icons::paint(&painter, icon, Icon::Audio, theme::text_dim()),
                    Kind::Video | Kind::Image => icons::paint(&painter, icon, Icon::Film, theme::text_dim()),
                    Kind::Project | Kind::Caption => icons::paint(&painter, icon, Icon::Sequence, theme::text_dim()),
                }
                let info = browser.probes.get(&entry.path).and_then(Option::as_ref);
                let mut x = row.left() + 4.0;
                for (c, w) in widths.iter().enumerate() {
                    let text = column_text(entry, c, info);
                    let at = x + if c == 0 { 20.0 } else { 0.0 };
                    let clip = Rect::from_min_max(pos2(at, row.top()), pos2(x + w - 6.0, row.bottom()));
                    ui.painter_at(clip).text(
                        pos2(at, row.center().y),
                        Align2::LEFT_CENTER,
                        text,
                        theme::ui(11.5),
                        if c == 0 { theme::text() } else { theme::text_dim() },
                    );
                    x += w;
                }
                if response.clicked() || response.secondary_clicked() && !selected {
                    let modifiers = ui.input(|i| i.modifiers);
                    todo.push(Do::Choose(i, modifiers.command, modifiers.shift));
                }
                if response.double_clicked() {
                    todo.push(Do::Open(i));
                }
                let path = entry.path.clone();
                let folder = entry.kind == Kind::Folder;
                let favorite = app.prefs.media_browser.favorites.contains(&path);
                response.context_menu(|ui| {
                    theme::menu_style(ui.style_mut());
                    if ui.button(t!("가져오기")).clicked() {
                        todo.push(Do::Import);
                        ui.close();
                    }
                    if !folder && entry.kind.media() && ui.button(t!("소스 모니터에서 열기")).clicked() {
                        todo.push(Do::OpenInSource);
                        ui.close();
                    }
                    if folder {
                        let label = if favorite {
                            t!("즐겨찾기에서 제거")
                        } else {
                            t!("즐겨찾기에 추가")
                        };
                        if ui.button(label).clicked() {
                            todo.push(Do::Favorite(path.clone(), !favorite));
                            ui.close();
                        }
                    }
                    ui.separator();
                    if ui.button(super::project_panel::reveal_label()).clicked() {
                        todo.push(Do::Reveal(path.clone()));
                        ui.close();
                    }
                });
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_extensions_are_import_extensions_and_kinds_follow_them() {
        for ext in AUDIO_EXTENSIONS {
            assert!(IMPORT_EXTENSIONS.contains(ext), "{ext}");
        }
        let kind = |name: &str| kind_of(Path::new(name));
        assert_eq!(kind("a.MOV"), Some(Kind::Video));
        assert_eq!(kind("a.wav"), Some(Kind::Audio));
        assert_eq!(kind("a.png"), Some(Kind::Image));
        assert_eq!(kind("a.srt"), Some(Kind::Caption));
        assert_eq!(kind("a.fcpxml"), Some(Kind::Project));
        assert_eq!(kind("a.AAF"), Some(Kind::Project));
        assert_eq!(kind("a.omf"), Some(Kind::Project));
        assert_eq!(kind("a.txt"), None);
        assert!(passes("", Kind::Video, Path::new("a.mov")));
        assert!(passes("audio", Kind::Audio, Path::new("a.wav")));
        assert!(!passes("audio", Kind::Video, Path::new("a.mov")));
        assert!(passes("mov", Kind::Video, Path::new("a.MOV")));
        assert_eq!(format_size(1536), "2 KB");
    }

    #[test]
    fn the_file_type_menu_lists_each_extension_once() {
        let all = extensions();
        let unique: HashSet<_> = all.iter().collect();
        assert_eq!(unique.len(), all.len(), "{all:?}");
    }
}
