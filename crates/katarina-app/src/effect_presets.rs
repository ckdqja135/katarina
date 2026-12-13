//! 효과 사전 설정 모음: 앱에 들어 있는 사전 설정과 사용자 사전 설정.
//!
//! 사용자 사전 설정(저장하거나 가져온 것)은 설정 파일 옆의 `effect-presets.json`에 둔다(형식은
//! [`katarina_core::effect_preset::write_file`]). 읽을 수 없는 파일은 덮어쓰기 전에 사본을 남긴다
//! ([`crate::prefs::read_user_file`]).
//!
//! - 저장: 이름이 있어야 한다. 같은 폴더와 이름의 사용자 사전 설정은 바뀐다.
//! - 가져오기: 프리미어 `.prfpset`과 Katarina 사전 설정 파일. 같은 폴더와 이름이 이미 있으면 " (2)"처럼 번호를
//!   붙인다.
//! - 이름 바꾸기·지우기: 사용자 사전 설정만.

use std::fs;
use std::path::{Path, PathBuf};

use katarina_core::EffectPreset;
use katarina_core::effect_preset::{MAX_FILE_BYTES, builtin_presets, prfpset, read_file, write_file};
use katarina_i18n::{t, tf};

/// 설정 폴더 안의 사용자 사전 설정 파일 이름.
pub const FILE_NAME: &str = "effect-presets.json";
/// 내보내는 사전 설정 파일의 확장자.
pub const EXTENSION: &str = "json";

/// 가져온 결과.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Imported {
    pub added: usize,
    /// Katarina에 없는 효과뿐이라 건너뛴 사전 설정(이름과 그 효과들).
    pub skipped: Vec<prfpset::Skipped>,
    pub warnings: Vec<String>,
}

/// 내장과 사용자 사전 설정, 남기는 파일.
#[derive(Debug)]
pub struct EffectPresetLibrary {
    builtin: Vec<EffectPreset>,
    user: Vec<EffectPreset>,
    file: Option<PathBuf>,
    /// 원래 파일을 읽지 못했고 사본도 남기지 못했다: 그 파일을 덮어쓰지 않는다.
    keep_file: bool,
}

impl EffectPresetLibrary {
    /// `file`에서 읽는다. 없거나 읽을 수 없으면 사용자 사전 설정이 없다. `None`이면 파일에 남기지 않는다(테스트).
    pub fn load(file: Option<PathBuf>) -> Self {
        let mut library = Self {
            builtin: builtin_presets(),
            user: Vec::new(),
            file,
            keep_file: false,
        };
        if let Some(path) = &library.file {
            let (read, writable) = crate::prefs::read_user_file(path, read_file);
            library.user = read.unwrap_or_default();
            library.keep_file = !writable;
        }
        library
    }

    pub fn builtin(&self) -> &[EffectPreset] {
        &self.builtin
    }

    pub fn user(&self) -> &[EffectPreset] {
        &self.user
    }

    /// 사용자 사전 설정을 경로(폴더 ▸ 이름)로 찾는다.
    pub fn find(&self, path: &str) -> Option<&EffectPreset> {
        self.user.iter().find(|p| p.path() == path)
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
            let temp = path.with_extension("json.tmp");
            fs::write(&temp, write_file(&self.user))?;
            fs::rename(&temp, path)
        };
        write().map_err(|e| tf!("사전 설정 파일을 쓰지 못했습니다: {e}", e))
    }

    /// 사전 설정을 저장한다. 같은 폴더와 이름의 사용자 사전 설정은 바뀐다.
    pub fn save(&mut self, mut preset: EffectPreset) -> Result<(), String> {
        preset.name = preset.name.trim().to_string();
        if preset.name.is_empty() {
            return Err(t!("사전 설정 이름을 입력하세요.").into());
        }
        preset.builtin = false;
        let before = self.user.clone();
        match self.user.iter().position(|p| p.path() == preset.path()) {
            Some(i) => self.user[i] = preset,
            None => self.user.push(preset),
        }
        self.persist().inspect_err(|_| self.user = before)
    }

    /// 사용자 사전 설정의 이름을 바꾼다(같은 폴더에 같은 이름이 있으면 거부한다).
    pub fn rename(&mut self, path: &str, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err(t!("사전 설정 이름을 입력하세요.").into());
        }
        let i = self
            .user
            .iter()
            .position(|p| p.path() == path)
            .ok_or(t!("사전 설정이 없습니다."))?;
        let mut renamed = self.user[i].clone();
        renamed.name = name.to_string();
        if self
            .user
            .iter()
            .enumerate()
            .any(|(j, p)| j != i && p.path() == renamed.path())
        {
            return Err(tf!("‘{name}’ 사전 설정이 이미 있습니다.", name));
        }
        let before = std::mem::replace(&mut self.user[i], renamed);
        self.persist().inspect_err(|_| self.user[i] = before)
    }

    /// 사용자 사전 설정을 지운다.
    pub fn delete(&mut self, path: &str) -> Result<(), String> {
        let i = self
            .user
            .iter()
            .position(|p| p.path() == path)
            .ok_or(t!("사전 설정이 없습니다."))?;
        let removed = self.user.remove(i);
        self.persist().inspect_err(|_| self.user.insert(i, removed))
    }

    /// 파일의 사전 설정들을 사용자 사전 설정에 더한다. `.prfpset`이면 프리미어 사전 설정으로 읽는다.
    pub fn import(&mut self, file: &Path) -> Result<Imported, String> {
        let shown = file.display();
        let size = fs::metadata(file).map_err(|e| format!("{shown}: {e}"))?.len();
        if size > MAX_FILE_BYTES {
            return Err(tf!("{shown}: 사전 설정 파일이 너무 큽니다.", shown));
        }
        let bytes = fs::read(file).map_err(|e| format!("{shown}: {e}"))?;
        let premiere = file.extension().is_some_and(|e| e.eq_ignore_ascii_case("prfpset"))
            || bytes.trim_ascii_start().starts_with(b"<");
        let (presets, skipped, warnings) = if premiere {
            let text = String::from_utf8_lossy(&bytes);
            let read = prfpset::read(&text).map_err(|e| format!("{shown}: {e}"))?;
            (read.presets, read.skipped, read.warnings)
        } else {
            (
                read_file(&bytes).map_err(|e| format!("{shown}: {e}"))?,
                Vec::new(),
                Vec::new(),
            )
        };
        let before = self.user.clone();
        let added = presets.len();
        for mut preset in presets {
            preset.builtin = false;
            let base = preset.name.clone();
            let mut n = 2;
            while self.user.iter().any(|p| p.path() == preset.path()) {
                preset.name = format!("{base} ({n})");
                n += 1;
            }
            self.user.push(preset);
        }
        if added > 0 {
            self.persist().inspect_err(|_| self.user = before)?;
        }
        Ok(Imported {
            added,
            skipped,
            warnings,
        })
    }
}

/// 사전 설정들을 파일로 쓴다.
pub fn export(presets: &[EffectPreset], to: &Path) -> Result<(), String> {
    let presets: Vec<EffectPreset> = presets
        .iter()
        .cloned()
        .map(|mut p| {
            // 내장 사전 설정의 이름과 폴더는 지금 언어로 쓴다.
            if p.builtin {
                p.name = katarina_i18n::t_dyn(&p.name).to_string();
                p.folder = p.folder.iter().map(|f| katarina_i18n::t_dyn(f).to_string()).collect();
                p.description = katarina_i18n::t_dyn(&p.description).to_string();
            }
            p
        })
        .collect();
    fs::write(to, write_file(&presets)).map_err(|e| format!("{}: {e}", to.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("katarina-effect-presets-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn saved_renamed_and_deleted_presets_are_kept_in_the_file() {
        let dir = temp("save");
        let file = dir.join(FILE_NAME);
        let mut library = EffectPresetLibrary::load(Some(file.clone()));
        assert_eq!(library.builtin().len(), 10);
        assert!(library.save(EffectPreset::new("  ")).is_err());
        library.save(EffectPreset::new(" 내 흐림 ")).unwrap();
        let mut again = EffectPreset::new("내 흐림");
        again.description = "바뀜".into();
        library.save(again).unwrap();
        assert_eq!(library.user().len(), 1);
        let reopened = EffectPresetLibrary::load(Some(file.clone()));
        assert_eq!(reopened.find("내 흐림").unwrap().description, "바뀜");
        library.save(EffectPreset::new("다른 것")).unwrap();
        assert!(library.rename("내 흐림", "다른 것").is_err());
        library.rename("내 흐림", "새 이름").unwrap();
        library.delete("다른 것").unwrap();
        let reopened = EffectPresetLibrary::load(Some(file));
        let names: Vec<&str> = reopened.user().iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["새 이름"]);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn exported_presets_import_with_numbered_names_and_unreadable_files_are_not_overwritten() {
        let dir = temp("import");
        let mut library = EffectPresetLibrary::load(None);
        let exported = dir.join("presets.json");
        export(&library.builtin()[..2], &exported).unwrap();
        assert_eq!(library.import(&exported).unwrap().added, 2);
        library.import(&exported).unwrap();
        let paths: Vec<String> = library.user().iter().map(EffectPreset::path).collect();
        assert_eq!(
            paths,
            vec![
                "흐림 ▸ 흐림 인",
                "흐림 ▸ 흐림 아웃",
                "흐림 ▸ 흐림 인 (2)",
                "흐림 ▸ 흐림 아웃 (2)"
            ]
        );
        // 다른 파일은 거부한다.
        let junk = dir.join("junk.json");
        fs::write(&junk, b"{}").unwrap();
        assert!(library.import(&junk).is_err());
        // 읽을 수 없는 사전 설정 파일은 사본을 남기고 새로 쓴다.
        let file = dir.join(FILE_NAME);
        fs::write(&file, b"broken").unwrap();
        let mut library = EffectPresetLibrary::load(Some(file.clone()));
        library.save(EffectPreset::new("새것")).unwrap();
        assert_eq!(fs::read(dir.join(format!("{FILE_NAME}.bak"))).unwrap(), b"broken");
        let _ = fs::remove_dir_all(dir);
    }
}
