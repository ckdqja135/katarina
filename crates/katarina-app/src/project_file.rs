//! 프로젝트 파일 읽기·쓰기.
//!
//! 쓸 때는 같은 폴더의 임시 파일에 다 쓰고 디스크에 내린 뒤 이름을 바꾼다. 쓰는 도중에
//! 앱이 꺼지거나 디스크가 차도 원래 파일은 그대로 남는다. 임시 파일 이름은 쓸 때마다 달라서,
//! 자동 저장 작업 스레드가 같은 파일을 동시에 써도 서로 섞이지 않는다.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use katarina_core::{Project, ProjectFileError};

/// 프로젝트 파일 확장자.
pub const EXTENSION: &str = "katarina";

#[derive(Debug)]
pub enum ReadError {
    Io(io::Error),
    Format(ProjectFileError),
}

/// 확장자가 없으면 붙인다.
pub fn with_extension(mut path: PathBuf) -> PathBuf {
    if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case(EXTENSION)) {
        path.as_mut_os_string().push(format!(".{EXTENSION}"));
    }
    path
}

pub fn write(path: &Path, project: &Project) -> io::Result<()> {
    replace(path, project.to_json().as_bytes())
}

/// `path`를 `bytes`로 한 번에 바꾼다. 실패하면 원래 파일은 그대로다.
pub fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temp = stage(path, bytes)?;
    let result = fs::rename(&temp, path);
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// 새 파일 `path`를 만든다. 다 쓴 임시 파일을 그 이름에 걸어서, 반쯤 쓴 파일이 보이지 않고 이미 있는
/// 파일은 덮어쓰지 않는다(있으면 `AlreadyExists`).
pub fn create_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temp = stage(path, bytes)?;
    let result = match fs::hard_link(&temp, path) {
        // 하드 링크가 없는 파일 시스템(exFAT 등)에서는 비어 있는 이름으로 옮긴다.
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists && !path.exists() => fs::rename(&temp, path),
        other => other,
    };
    let _ = fs::remove_file(&temp);
    result
}

/// 파일 `name`을 쓸 때 [`stage`]가 그 옆에 만드는 임시 파일 이름의 앞부분.
fn temp_prefix(name: &str) -> String {
    format!(".{name}.저장 중 ")
}

/// `file`이 `name`을 쓰던 임시 파일([`stage`])의 이름인지. 쓰는 도중에 앱이 꺼지면 남는다.
pub fn is_temp_for(file: &str, name: &str) -> bool {
    file.strip_prefix(&temp_prefix(name))
        .and_then(|rest| rest.split_once('-'))
        .is_some_and(|(pid, n)| {
            [pid, n]
                .iter()
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        })
}

/// `path`와 같은 폴더의 새 임시 파일에 `bytes`를 다 쓰고 디스크에 내린다. 그 임시 파일을 돌려준다.
pub fn stage(path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path.file_name().ok_or_else(|| io::Error::other("no file name"))?;
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let temp = folder.join(format!(
        "{}{}-{n}",
        temp_prefix(&name.to_string_lossy()),
        std::process::id()
    ));
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&temp)?;
    let result = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    match result {
        Ok(()) => Ok(temp),
        Err(error) => {
            let _ = fs::remove_file(&temp);
            Err(error)
        }
    }
}

pub fn read(path: &Path) -> Result<Project, ReadError> {
    let text = fs::read_to_string(path).map_err(ReadError::Io)?;
    Project::from_json(&text).map_err(ReadError::Format)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writing_replaces_the_file_in_one_step_and_reads_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("여행.katarina");
        std::fs::write(&path, b"old").unwrap();
        write(&path, &Project::new()).unwrap();
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(
            names,
            [std::ffi::OsString::from("여행.katarina")],
            "no temporary file is left"
        );
        let project = read(&path).unwrap();
        assert!(project.sequence().is_none());
        assert!(matches!(read(&dir.path().join("없음.katarina")), Err(ReadError::Io(_))));
        std::fs::write(&path, b"{}").unwrap();
        assert!(matches!(
            read(&path),
            Err(ReadError::Format(ProjectFileError::NotAProject))
        ));
    }

    #[test]
    fn a_new_file_never_replaces_an_existing_one_and_temp_names_are_recognised() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("새.json");
        create_new(&path, b"first").unwrap();
        let error = create_new(&path, b"second").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            1,
            "no temporary file is left"
        );

        let temp = stage(&path, b"x").unwrap();
        let temp_name = temp.file_name().unwrap().to_str().unwrap();
        assert!(is_temp_for(temp_name, "새.json"), "{temp_name}");
        assert!(!is_temp_for(temp_name, "새.jso"));
        for other in [
            "새.json",
            ".새.json.저장 중 ",
            ".새.json.저장 중 1-",
            ".새.json.저장 중 a-1",
            ".새.json.저장 중 1-2 3",
        ] {
            assert!(!is_temp_for(other, "새.json"), "{other}");
        }
        std::fs::remove_file(temp).unwrap();
    }

    #[test]
    fn the_extension_is_added_once() {
        assert_eq!(
            with_extension(PathBuf::from("/a/여행")),
            PathBuf::from("/a/여행.katarina")
        );
        assert_eq!(
            with_extension(PathBuf::from("/a/여행.katarina")),
            PathBuf::from("/a/여행.katarina")
        );
        assert_eq!(
            with_extension(PathBuf::from("/a/v1.2")),
            PathBuf::from("/a/v1.2.katarina")
        );
    }
}
