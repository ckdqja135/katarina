//! 프로젝트 파일 읽기·쓰기.
//!
//! 쓸 때는 같은 폴더의 임시 파일에 다 쓰고 디스크에 내린 뒤 이름을 바꾼다. 쓰는 도중에
//! 앱이 꺼지거나 디스크가 차도 원래 파일은 그대로 남는다.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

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
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path.file_name().ok_or_else(|| io::Error::other("no file name"))?;
    let temp = folder.join(format!(".{}.저장 중", name.to_string_lossy()));
    let result = (|| {
        let mut file = fs::File::create(&temp)?;
        file.write_all(project.to_json().as_bytes())?;
        file.sync_all()?;
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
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
