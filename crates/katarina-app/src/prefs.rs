//! 앱 설정 파일(`preferences.json`): 최근 프로젝트 목록, 설정 창의 값(자동 저장과 [`categories`]의 범주들), 오디오
//! 미터의 표시, 보이스오버 녹음 설정.
//!
//! 운영체제의 앱 데이터 폴더에 둔다(macOS `~/Library/Application Support/Katarina`, Windows
//! `%APPDATA%\Katarina`, 그 밖은 `$XDG_DATA_HOME/katarina` 또는 `~/.local/share/katarina`).
//! FilmCraft와 같이 최근 프로젝트는 새것부터 10개까지 기억하고, 열거나 저장할 때 더한다.
//! 파일에 없는 항목은 기본값으로 읽으므로 예전 파일도 그대로 읽힌다. 읽을 수 없거나 더 새 버전의
//! Katarina가 쓴 파일은 덮어쓰기 전에 `preferences.json.bak`(있으면 `preferences.json.1.bak`, …)으로
//! 남기고, 남기지 못하면 이번 실행에서는 설정 파일을 쓰지 않는다.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use katarina_i18n::{t, tn};
use serde::{Deserialize, Serialize};

use crate::project_file;

mod categories;
pub use categories::*;

/// 기억하는 최근 프로젝트 수.
pub const RECENT_LIMIT: usize = 10;
/// 설정 파일 형식의 버전. 이 값이 없는 예전 파일도 같은 형식이다.
pub const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// 파일 형식의 버전([`VERSION`]).
    pub version: u32,
    /// 최근에 열거나 저장한 프로젝트(새것부터).
    pub recent_projects: Vec<PathBuf>,
    /// 설정 ▸ 자동 저장.
    pub auto_save: AutoSavePrefs,
    /// 오디오 미터의 표시(미터를 오른쪽 클릭해 고른다).
    pub meters: MeterPrefs,
    /// 시퀀스 ▸ 재생 헤드 따라 선택(FilmCraft처럼 앱을 다시 켜도 남는다).
    pub selection_follows_playhead: bool,
    /// 편집 ▸ 키보드 단축키에서 기본값과 다르게 바꾼 단축키: 명령 이름 → 단축키 글자([`crate::keymap`]).
    pub shortcuts: BTreeMap<String, Vec<String>>,
    /// 보기 ▸ 안내선 템플릿(FilmCraft처럼 모든 프로젝트에서 쓴다).
    pub guide_templates: Vec<crate::guides::GuideTemplate>,
    /// 보기 ▸ 프록시 전환: 모니터가 그림을 프록시에서 읽는다(FilmCraft 환경 설정 ▸ 미디어 ▸ 프록시 사용).
    pub proxies: bool,
    /// 미디어 브라우저의 즐겨찾기·최근 디렉터리·마지막 폴더·표시할 파일 형식.
    pub media_browser: MediaBrowserPrefs,
    /// 보이스오버 녹음 설정(FilmCraft처럼 앱을 다시 켜도 남는다).
    pub voice_over: VoiceOverPrefs,
    /// AI ▸ AI 설정…(키는 여기 두지 않고 키체인에 둔다).
    pub ai: crate::ai::AiPrefs,
    /// 파일 ▸ 내보내기 ▸ 유튜브의 OAuth 클라이언트 ID(보안 비밀번호와 토큰은 키체인에 둔다).
    pub youtube: crate::youtube::YoutubePrefs,
    /// 효과 사전 설정 패널의 즐겨찾기(내장은 `builtin:`, 사용자 것은 `user:` 뒤에 폴더 ▸ 이름).
    pub effect_preset_favorites: Vec<String>,
    /// 파일 ▸ 프로젝트 설정의 스크래치 디스크·수집 대상으로 이 컴퓨터에서 고른 폴더. 프로젝트 파일에 적힌 폴더는
    /// 여기 있거나 프로젝트 폴더 안일 때만 쓴다(FilmCraft와 같다).
    pub scratch_folders: Vec<String>,
    /// 설정 창의 다른 범주(일반, 모양, 오디오…). 파일에는 범주마다 맨 위에 쓴다(`"timeline": {…}`).
    #[serde(flatten)]
    pub settings: Settings,
    /// 읽을 수 없거나 더 새 버전인 원래 파일의 사본을 남기지 못했다: 그 파일을 덮어쓰지 않는다.
    #[serde(skip)]
    keep_file: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            version: VERSION,
            recent_projects: Vec::new(),
            auto_save: AutoSavePrefs::default(),
            meters: MeterPrefs::default(),
            selection_follows_playhead: false,
            shortcuts: BTreeMap::new(),
            guide_templates: Vec::new(),
            proxies: false,
            media_browser: MediaBrowserPrefs::default(),
            voice_over: VoiceOverPrefs::default(),
            ai: crate::ai::AiPrefs::default(),
            youtube: crate::youtube::YoutubePrefs::default(),
            effect_preset_favorites: Vec::new(),
            scratch_folders: Vec::new(),
            settings: Settings::default(),
            keep_file: false,
        }
    }
}

/// 미디어 브라우저(FilmCraft `MediaBrowserPrefs`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaBrowserPrefs {
    pub favorites: Vec<PathBuf>,
    /// 최근에 본 폴더(새것부터, 10개까지).
    pub recent: Vec<PathBuf>,
    /// 마지막에 본 폴더(다음에 켜면 여기서 시작한다).
    pub last_dir: Option<PathBuf>,
    /// 표시할 파일 형식: 비면 지원하는 모든 파일, 아니면 종류(video·audio·image·project·caption)나 확장자.
    pub file_types: String,
}

/// 보이스오버 녹음 설정(FilmCraft `VoiceOverPrefs`). 기본값과 범위는 FilmCraft와 같다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceOverPrefs {
    /// 소스: 입력 장치 이름(비면 시스템 기본 입력).
    pub source: String,
    /// 녹음할 입력 채널(0부터). 파일은 모노다.
    pub input_channel: u32,
    /// 녹음 파일과 항목의 이름("<이름> <n>.wav").
    pub name: String,
    /// 프리롤: 녹음 시작점보다 이만큼 앞에서 재생한다(밀리초).
    pub preroll_ms: u32,
    /// 포스트롤: 펀치 아웃(끝 표시) 뒤로 이만큼 더 재생한다(밀리초).
    pub postroll_ms: u32,
}

impl Default for VoiceOverPrefs {
    fn default() -> Self {
        Self {
            source: String::new(),
            input_channel: 0,
            // 기본 이름은 표의 열쇠로 남기고 쓸 때 옮긴다(설정 파일에는 한국어로 남는다).
            name: tn!("보이스오버").into(),
            preroll_ms: 2000,
            postroll_ms: 2000,
        }
    }
}

impl VoiceOverPrefs {
    /// 프리롤·포스트롤의 범위(밀리초, 0–60초).
    pub const ROLL_MS: std::ops::RangeInclusive<u32> = 0..=60_000;

    /// 값을 범위 안으로 넣는다. 빈 이름은 기본 이름이다.
    pub fn clamp(&mut self) {
        let r = Self::ROLL_MS;
        self.preroll_ms = self.preroll_ms.clamp(*r.start(), *r.end());
        self.postroll_ms = self.postroll_ms.clamp(*r.start(), *r.end());
        self.input_channel = self.input_channel.min(63);
        if self.name.trim().is_empty() {
            self.name = Self::default().name;
        }
    }
}

/// 설정 ▸ 자동 저장. 기본값과 범위는 FilmCraft와 같다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoSavePrefs {
    /// "프로젝트 자동 저장".
    pub enabled: bool,
    /// "자동 저장 간격"(분).
    pub interval_minutes: u32,
    /// "최대 프로젝트 버전 수".
    pub max_versions: u32,
    /// "자동 저장 시 현재 프로젝트도 저장".
    pub save_current_project: bool,
    /// "저장 안 된 변경 사항의 복구본 유지".
    pub recovery_journal: bool,
    /// "최소 업데이트 간격"(초): 편집이 이어져도 이만큼 지나면 복구본을 쓴다.
    pub recovery_interval_seconds: u32,
}

impl Default for AutoSavePrefs {
    fn default() -> Self {
        Self {
            enabled: true,
            interval_minutes: 5,
            max_versions: 20,
            save_current_project: false,
            recovery_journal: true,
            recovery_interval_seconds: 5,
        }
    }
}

impl AutoSavePrefs {
    /// 자동 저장 간격(분)의 범위.
    pub const INTERVAL: std::ops::RangeInclusive<u32> = 1..=1440;
    /// 최대 프로젝트 버전 수의 범위.
    pub const VERSIONS: std::ops::RangeInclusive<u32> = 1..=1000;
    /// 복구본 최소 업데이트 간격(초)의 범위.
    pub const RECOVERY_INTERVAL: std::ops::RangeInclusive<u32> = 1..=600;

    /// 값을 범위 안으로 넣는다.
    pub fn clamp(&mut self) {
        let fit = |v: u32, r: std::ops::RangeInclusive<u32>| v.clamp(*r.start(), *r.end());
        self.interval_minutes = fit(self.interval_minutes, Self::INTERVAL);
        self.max_versions = fit(self.max_versions, Self::VERSIONS);
        self.recovery_interval_seconds = fit(self.recovery_interval_seconds, Self::RECOVERY_INTERVAL);
    }
}

/// 오디오 미터의 표시. 막대 모양 말고는 Premiere의 오디오 미터 메뉴와 같다(FilmCraft에는 없다).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeterPrefs {
    /// 막대 모양(미터를 클릭할 때마다 다음 것으로).
    pub style: BarStyle,
    /// 보이는 범위(dB): 맨 아래가 −`range_db`dB다. [`MeterPrefs::RANGES`] 가운데 하나.
    pub range_db: u32,
    /// 초록 칸을 아래에서 위로 밝아지게 그린다. 끄면 칸마다 한 색이다.
    pub gradient: bool,
    /// 최고점 표시가 재생을 다시 시작하거나 초기화할 때까지 머문다. 끄면 천천히 내려온다.
    pub static_peaks: bool,
    /// 최저점 표시: 막대가 최근에 내려간 가장 낮은 자리에 선을 긋는다.
    pub valleys: bool,
}

impl Default for MeterPrefs {
    fn default() -> Self {
        Self {
            style: BarStyle::Smooth,
            range_db: 60,
            gradient: true,
            static_peaks: false,
            valleys: false,
        }
    }
}

/// 오디오 미터의 막대 모양.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BarStyle {
    /// 틈 없이 차오르는 막대.
    #[default]
    Smooth,
    /// 틈을 둔 칸이 하나씩 켜진다(꺼진 칸도 어둡게 보인다).
    Led,
    /// 절반 굵기의 막대.
    Thin,
    /// 끝이 둥근 막대가 지금 높이의 색 하나로 찬다.
    Rounded,
}

impl BarStyle {
    /// 클릭할 때 바뀌는 차례.
    pub const ALL: [BarStyle; 4] = [BarStyle::Smooth, BarStyle::Led, BarStyle::Thin, BarStyle::Rounded];

    pub fn name(self) -> &'static str {
        match self {
            BarStyle::Smooth => t!("매끄러운 막대"),
            BarStyle::Led => t!("LED 칸"),
            BarStyle::Thin => t!("가는 막대"),
            BarStyle::Rounded => t!("둥근 막대"),
        }
    }

    /// 다음 모양(마지막 다음은 처음).
    pub fn next(self) -> BarStyle {
        let at = Self::ALL.iter().position(|s| *s == self).unwrap_or(0);
        Self::ALL[(at + 1) % Self::ALL.len()]
    }
}

impl MeterPrefs {
    /// 고를 수 있는 범위(dB).
    pub const RANGES: [u32; 6] = [120, 96, 72, 60, 48, 24];

    /// 모르는 범위는 기본값으로 둔다.
    pub fn clamp(&mut self) {
        if !Self::RANGES.contains(&self.range_db) {
            self.range_db = Self::default().range_db;
        }
    }
}

impl Prefs {
    /// 파일에서 읽는다. 없거나 읽을 수 없으면 기본값이고, 더 새 버전의 파일이면 아는 항목만 읽는다. 둘 다
    /// 원래 파일을 사본으로 남긴다(나중에 저장하면 그 파일을 덮어쓰므로).
    pub fn load(path: &Path) -> Prefs {
        let Ok(bytes) = fs::read(path) else {
            return Prefs::default();
        };
        let (mut prefs, problem) = match serde_json::from_slice::<Prefs>(&bytes) {
            Ok(prefs) if prefs.version <= VERSION => (prefs, None),
            Ok(prefs) => {
                let why = format!("written by a newer Katarina (version {})", prefs.version);
                (prefs, Some(why))
            }
            Err(error) => (Prefs::default(), Some(error.to_string())),
        };
        if let Some(why) = problem {
            match keep_copy(path, &bytes) {
                Ok(copy) => log::warn!("{}: {why}; kept it as {}", path.display(), copy.display()),
                Err(error) => {
                    log::warn!(
                        "{}: {why}; could not keep a copy ({error}), so it will not be overwritten",
                        path.display()
                    );
                    prefs.keep_file = true;
                }
            }
        }
        prefs.version = VERSION;
        prefs.auto_save.clamp();
        prefs.meters.clamp();
        prefs.voice_over.clamp();
        prefs.settings.clamp();
        prefs
    }

    /// 임시 파일에 쓴 뒤 바꿔치기한다.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if self.keep_file {
            return Err(io::Error::other(
                "the preferences file could not be read and no copy of it could be kept",
            ));
        }
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let temp = path.with_extension("json.tmp");
        fs::write(&temp, serde_json::to_string_pretty(self).expect("prefs serialize"))?;
        fs::rename(&temp, path)
    }

    /// 프로젝트를 최근 목록 맨 앞에 둔다. 같은 파일은 한 번만 남고, 10개를 넘으면 오래된 것을 뺀다.
    pub fn add_recent(&mut self, project: &Path) {
        self.recent_projects.retain(|p| p != project);
        self.recent_projects.insert(0, project.to_path_buf());
        self.recent_projects.truncate(RECENT_LIMIT);
    }
}

/// 앱 데이터 폴더의 사용자 파일(사전 설정)을 읽는다: (읽은 내용, 나중에 덮어써도 되는지). 없으면 `(None, true)`.
/// `parse`가 받지 못한 내용이면 설정 파일처럼 덮어쓰기 전에 사본(`.bak`)을 남기고, 사본을 남기지 못했거나 파일을
/// 열지 못했으면 덮어쓰면 안 된다(`false`).
pub(crate) fn read_user_file<T>(path: &Path, parse: impl FnOnce(&[u8]) -> Result<T, String>) -> (Option<T>, bool) {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return (None, true),
        Err(e) => {
            log::warn!("{}: {e}; it will not be overwritten", path.display());
            return (None, false);
        }
    };
    match parse(&bytes) {
        Ok(value) => (Some(value), true),
        Err(why) => match keep_copy(path, &bytes) {
            Ok(copy) => {
                log::warn!("{}: {why}; kept it as {}", path.display(), copy.display());
                (None, true)
            }
            Err(e) => {
                log::warn!(
                    "{}: {why}; could not keep a copy ({e}), so it will not be overwritten",
                    path.display()
                );
                (None, false)
            }
        },
    }
}

/// `bytes`(읽을 수 없거나 더 새 버전인 `path`의 내용)를 `<이름>.bak`, `<이름>.1.bak`, … 중 처음 비어 있는
/// 이름에 새 파일로 남긴다. 이미 있는 파일은 덮어쓰지 않고, 같은 내용이 이미 있으면 그 파일을 돌려준다.
fn keep_copy(path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("no file name"))?
        .to_string_lossy();
    for n in 0..10 {
        let copy = path.with_file_name(if n == 0 {
            format!("{name}.bak")
        } else {
            format!("{name}.{n}.bak")
        });
        match project_file::create_new(&copy, bytes) {
            Ok(()) => return Ok(copy),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                if fs::read(&copy).is_ok_and(|kept| kept == bytes) {
                    return Ok(copy);
                }
            }
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("no free name for a copy"))
}

/// 운영체제의 앱 데이터 폴더 안 설정 파일 경로. 알 수 없으면 `None`.
pub fn default_path() -> Option<PathBuf> {
    let env = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let folder = if cfg!(target_os = "macos") {
        env("HOME")?.join("Library/Application Support/Katarina")
    } else if cfg!(target_os = "windows") {
        env("APPDATA")?.join("Katarina")
    } else {
        env("XDG_DATA_HOME")
            .or_else(|| env("HOME").map(|h| h.join(".local/share")))?
            .join("katarina")
    };
    Some(folder.join("preferences.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_projects_are_newest_first_without_duplicates_and_capped() {
        let mut prefs = Prefs::default();
        for n in 0..12 {
            prefs.add_recent(Path::new(&format!("/p/{n}.katarina")));
        }
        prefs.add_recent(Path::new("/p/5.katarina"));
        assert_eq!(prefs.recent_projects.len(), RECENT_LIMIT);
        assert_eq!(prefs.recent_projects[0], Path::new("/p/5.katarina"));
        assert_eq!(prefs.recent_projects[1], Path::new("/p/11.katarina"));
        assert_eq!(
            prefs
                .recent_projects
                .iter()
                .filter(|p| p.ends_with("5.katarina"))
                .count(),
            1
        );
    }

    #[test]
    fn saved_preferences_load_back_and_a_bad_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("설정").join("preferences.json");
        let mut prefs = Prefs::default();
        prefs.add_recent(Path::new("/p/편집.katarina"));
        prefs.save(&path).unwrap();
        assert_eq!(Prefs::load(&path), prefs);
        fs::write(&path, "not json").unwrap();
        assert_eq!(Prefs::load(&path), Prefs::default());
        assert_eq!(Prefs::load(&dir.path().join("없음.json")), Prefs::default());
    }

    #[test]
    fn a_corrupt_or_newer_file_is_kept_before_it_can_be_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preferences.json");
        let bak = |name: &str| dir.path().join(name);
        // 망가진 파일: 기본값으로 시작하고 원래 내용을 .bak에 남긴다. 다시 읽어도 사본은 하나다.
        fs::write(&path, b"{not json").unwrap();
        assert_eq!(Prefs::load(&path), Prefs::default());
        assert_eq!(Prefs::load(&path), Prefs::default());
        assert_eq!(fs::read(bak("preferences.json.bak")).unwrap(), b"{not json");
        assert!(!bak("preferences.json.1.bak").exists());
        // 이제 저장해도 원래 내용은 남아 있다.
        Prefs::default().save(&path).unwrap();
        assert_eq!(fs::read(bak("preferences.json.bak")).unwrap(), b"{not json");

        // 더 새 버전: 아는 항목은 쓰고, 이미 있는 다른 사본은 덮어쓰지 않고 다음 이름에 남긴다.
        let newer = r#"{"version": 2, "recent_projects": ["/p/새.katarina"], "future": {"x": 1}}"#;
        fs::write(&path, newer).unwrap();
        let prefs = Prefs::load(&path);
        assert_eq!(prefs.recent_projects, [PathBuf::from("/p/새.katarina")]);
        assert_eq!(prefs.version, VERSION);
        assert_eq!(fs::read(bak("preferences.json.bak")).unwrap(), b"{not json");
        assert_eq!(fs::read_to_string(bak("preferences.json.1.bak")).unwrap(), newer);
        prefs.save(&path).unwrap();
        let written: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(written["version"], VERSION);

        // 사본을 남길 곳이 없으면 그 파일을 덮어쓰지 않는다.
        for n in 2..10 {
            fs::create_dir(bak(&format!("preferences.json.{n}.bak"))).unwrap();
        }
        let wrong = br#"{"recent_projects": 5}"#;
        fs::write(&path, wrong).unwrap();
        let prefs = Prefs::load(&path);
        assert_eq!(prefs.recent_projects, Vec::<PathBuf>::new());
        assert!(prefs.save(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), wrong);
    }

    #[test]
    fn auto_save_prefs_default_load_from_old_files_and_are_clamped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preferences.json");
        // 자동 저장 설정이 없던 예전 파일: 최근 목록은 그대로, 자동 저장은 기본값.
        fs::write(&path, r#"{"recent_projects": ["/p/편집.katarina"]}"#).unwrap();
        let prefs = Prefs::load(&path);
        assert_eq!(prefs.recent_projects, [PathBuf::from("/p/편집.katarina")]);
        assert_eq!(prefs.auto_save, AutoSavePrefs::default());
        assert!(prefs.auto_save.enabled && prefs.auto_save.recovery_journal);
        assert_eq!(
            (prefs.auto_save.interval_minutes, prefs.auto_save.max_versions),
            (5, 20)
        );
        // 일부만 있으면 나머지는 기본값, 범위를 벗어난 값은 범위 안으로.
        fs::write(
            &path,
            r#"{"auto_save": {"interval_minutes": 0, "max_versions": 5000, "save_current_project": true}}"#,
        )
        .unwrap();
        let prefs = Prefs::load(&path);
        assert_eq!(prefs.auto_save.interval_minutes, 1);
        assert_eq!(prefs.auto_save.max_versions, 1000);
        assert!(prefs.auto_save.save_current_project);
        assert_eq!(prefs.auto_save.recovery_interval_seconds, 5);
        // 저장한 값은 다시 읽힌다.
        let mut prefs = Prefs::default();
        prefs.auto_save.interval_minutes = 12;
        prefs.auto_save.recovery_journal = false;
        prefs.save(&path).unwrap();
        assert_eq!(Prefs::load(&path), prefs);
    }

    #[test]
    fn settings_load_back_and_old_or_wrong_values_fall_back_to_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preferences.json");
        // 설정 창이 없던 예전 파일: 모든 범주가 기본값.
        fs::write(&path, r#"{"recent_projects": ["/p/편집.katarina"]}"#).unwrap();
        let prefs = Prefs::load(&path);
        assert_eq!(prefs.recent_projects, [PathBuf::from("/p/편집.katarina")]);
        assert_eq!(prefs.settings, Settings::default());

        // 형식이 틀린 항목은 기본값이고 같은 범주의 다른 항목은 살아 있다. 범주 전체가 틀려도 나머지는 읽는다. 모르는
        // 선택지는 기본값, 범위를 벗어난 값은 범위 안으로.
        let file = r##"{
            "recent_projects": ["/p/편집.katarina"],
            "trim": {"large_trim_offset": "많이", "large_trim_offset_audio": 7},
            "timeline": [1, 2],
            "appearance": {"dark_theme": "보라", "accessible_contrast": true, "highlight_color": "#12"},
            "playback": {"step_many_frames": 0},
            "labels": {"colors": {"violet": {"name": "보라 2", "color": "#ff0000"}}}
        }"##;
        fs::write(&path, file).unwrap();
        let prefs = Prefs::load(&path);
        assert_eq!(prefs.recent_projects, [PathBuf::from("/p/편집.katarina")]);
        let s = &prefs.settings;
        assert_eq!((s.trim.large_trim_offset, s.trim.large_trim_offset_audio), (5, 7));
        assert_eq!(s.timeline, TimelinePrefs::default());
        assert_eq!(s.appearance.dark_theme, "darkest");
        assert!(s.appearance.accessible_contrast);
        assert_eq!(s.appearance.highlight_color, DEFAULT_HIGHLIGHT);
        assert_eq!(s.playback.step_many_frames, 1);
        // 레이블이 하나뿐인 파일: 그 레이블은 바꾼 대로, 나머지는 원래 이름과 색.
        assert_eq!(s.labels.name(katarina_core::Label::Violet), "보라 2");
        assert_eq!(s.labels.rgb(katarina_core::Label::Violet), [255, 0, 0]);
        let iris = katarina_core::Label::Iris;
        assert_eq!(
            (s.labels.name(iris), s.labels.rgb(iris)),
            (iris.title().to_string(), iris.rgb())
        );

        // 바꾼 설정은 저장하고 그대로 다시 읽는다. 범주는 파일의 맨 위에 있다.
        let mut prefs = Prefs::default();
        prefs.settings.trim.large_trim_offset = 12;
        prefs.settings.timeline.still_image_duration = 48.0;
        prefs.settings.timeline.still_image_unit = "frames".into();
        prefs.settings.appearance.appearance_mode = "light".into();
        prefs.settings.media_cache.management = "olderThan".into();
        prefs.save(&path).unwrap();
        let written: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(written["trim"]["large_trim_offset"], 12);
        assert_eq!(Prefs::load(&path), prefs);
    }

    #[test]
    fn meter_prefs_default_load_from_old_files_and_unknown_ranges_reset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preferences.json");
        fs::write(&path, r#"{"recent_projects": []}"#).unwrap();
        assert_eq!(Prefs::load(&path).meters, MeterPrefs::default());
        fs::write(&path, r#"{"meters": {"range_db": 50, "static_peaks": true}}"#).unwrap();
        let prefs = Prefs::load(&path);
        assert_eq!(prefs.meters.range_db, 60);
        assert!(prefs.meters.static_peaks && prefs.meters.gradient && !prefs.meters.valleys);
        assert_eq!(prefs.meters.style, BarStyle::Smooth);
        let prefs = Prefs {
            meters: MeterPrefs {
                style: BarStyle::Led,
                range_db: 96,
                gradient: false,
                static_peaks: true,
                valleys: true,
            },
            ..Prefs::default()
        };
        prefs.save(&path).unwrap();
        assert_eq!(Prefs::load(&path), prefs);
    }
}
