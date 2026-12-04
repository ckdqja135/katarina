//! 앱 설정 파일(`preferences.json`): 지금은 최근 프로젝트 목록만 담는다.
//!
//! 운영체제의 앱 데이터 폴더에 둔다(macOS `~/Library/Application Support/Katarina`, Windows
//! `%APPDATA%\Katarina`, 그 밖은 `$XDG_DATA_HOME/katarina` 또는 `~/.local/share/katarina`).
//! FilmCraft와 같이 최근 프로젝트는 새것부터 10개까지 기억하고, 열거나 저장할 때 더한다.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// 기억하는 최근 프로젝트 수.
pub const RECENT_LIMIT: usize = 10;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// 최근에 열거나 저장한 프로젝트(새것부터).
    pub recent_projects: Vec<PathBuf>,
}

impl Prefs {
    /// 파일에서 읽는다. 없거나 읽을 수 없으면 기본값이다.
    pub fn load(path: &Path) -> Prefs {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// 임시 파일에 쓴 뒤 바꿔치기한다.
    pub fn save(&self, path: &Path) -> io::Result<()> {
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
}
