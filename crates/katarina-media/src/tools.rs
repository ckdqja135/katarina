//! FFmpeg·ffprobe 실행 파일 찾기와 기능 확인.

use std::env;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use crate::process::{Limits, RunError, command, run_limited};

/// 실행 파일이 있는 폴더를 직접 지정하는 환경 변수.
pub const TOOLS_DIR_ENV: &str = "KATARINA_FFMPEG_DIR";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FfmpegTools {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolError {
    /// 실행 파일을 찾지 못했다.
    NotFound { tool: &'static str },
    /// 찾았지만 실행할 수 없다.
    Unusable { tool: &'static str, detail: String },
    /// 내보내기에 필요한 인코더가 이 빌드에 없다.
    MissingEncoder { encoder: &'static str },
}

impl fmt::Display for ToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound { tool } => write!(f, "{tool} was not found"),
            Self::Unusable { tool, detail } => write!(f, "{tool} could not be run: {detail}"),
            Self::MissingEncoder { encoder } => write!(f, "this ffmpeg build has no {encoder} encoder"),
        }
    }
}

impl std::error::Error for ToolError {}

impl FfmpegTools {
    /// `KATARINA_FFMPEG_DIR` → 앱 실행 파일 옆 → `PATH` → 흔한 설치 위치 순으로 찾는다.
    ///
    /// 릴리스는 검증한 FFmpeg를 실행 파일 옆에 넣어 배포하므로, 사용자가 따로 설치한
    /// 다른 버전보다 그것을 먼저 쓴다. Finder나 탐색기에서 실행한 앱은 셸의 `PATH`를
    /// 물려받지 않으므로 Homebrew 등의 기본 위치도 함께 본다.
    pub fn locate() -> Result<Self, ToolError> {
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Some(dir) = env::var_os(TOOLS_DIR_ENV) {
            dirs.push(PathBuf::from(dir));
        }
        if let Some(exe_dir) = env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
            dirs.push(exe_dir);
        }
        if let Some(path) = env::var_os("PATH") {
            dirs.extend(env::split_paths(&path));
        }
        if cfg!(target_os = "macos") {
            dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"].map(PathBuf::from));
        }
        Self::locate_in(&dirs)
    }

    /// 주어진 폴더들에서만 찾는다.
    pub fn locate_in(dirs: &[PathBuf]) -> Result<Self, ToolError> {
        let find = |tool: &'static str| {
            let file = format!("{tool}{}", env::consts::EXE_SUFFIX);
            dirs.iter()
                .filter(|dir| !dir.as_os_str().is_empty())
                .map(|dir| dir.join(&file))
                .find(|candidate| candidate.is_file())
                .ok_or(ToolError::NotFound { tool })
        };
        Ok(Self {
            ffmpeg: find("ffmpeg")?,
            ffprobe: find("ffprobe")?,
        })
    }

    /// 이 FFmpeg의 인코더 목록을 읽고, 기본 내보내기에 필요한 H.264(libx264)와 AAC 인코더가 있는지
    /// 확인한다. ffmpeg를 한 번 실행한다.
    pub fn check_encoders(&self) -> Result<Encoders, ToolError> {
        let unusable = |detail: String| ToolError::Unusable { tool: "ffmpeg", detail };
        let output = command(&self.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-encoders"])
            .stderr(Stdio::null())
            .output()
            .map_err(|e| unusable(e.to_string()))?;
        if !output.status.success() {
            return Err(unusable(format!("exit status {}", output.status)));
        }
        let encoders = Encoders::parse(&String::from_utf8_lossy(&output.stdout));
        for encoder in ["libx264", "aac"] {
            if !encoders.has(encoder) {
                return Err(ToolError::MissingEncoder { encoder });
            }
        }
        Ok(encoders)
    }

    /// 클립 ▸ 오디오 옵션 ▸ 오디오 추출(FilmCraft `crates/engine/src/clip_ops/audio_options.rs`): 원본
    /// `source`의 오디오 스트림 `stream`(컨테이너 안의 번호, 모든 채널)을 16비트 WAV `out`으로 쓴다. `out`이
    /// 이미 있으면 덮어쓰지 않고 실패한다. `cancel`이 켜지면 FFmpeg를 끝낸다. 실패하거나 취소하면 쓰던 `out`을
    /// 지우고 FFmpeg의 오류 문장(취소면 "cancelled")을 돌려준다.
    pub fn extract_audio(&self, source: &Path, stream: u32, out: &Path, cancel: &AtomicBool) -> Result<(), String> {
        // 이름을 먼저 새 파일로 잡아 둔다: 실패하거나 취소했을 때 지우는 것은 이 파일뿐이다.
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(out)
            .map_err(|e| e.to_string())?;
        let mut cmd = command(&self.ffmpeg);
        cmd.args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-protocol_whitelist",
            "file",
            "-i",
        ])
        .arg(source)
        .args(["-map", &format!("0:{stream}"), "-vn", "-c:a", "pcm_s16le"])
        .arg(out);
        // 긴 원본은 오래 걸리므로 시간 제한은 두지 않고 취소로 멈춘다. FFmpeg는 표준 출력에 쓰지 않는다.
        let limits = Limits {
            timeout: Duration::MAX,
            max_stdout: 64 * 1024,
            cancel,
        };
        let result = match run_limited(&mut cmd, limits) {
            Ok(done) if done.status.success() => Ok(()),
            Ok(done) => Err(done.stderr.trim().to_string()),
            Err(RunError::Cancelled) => Err("cancelled".into()),
            Err(RunError::Spawn(e)) => Err(e.to_string()),
            Err(RunError::TimedOut) => Err("timed out".into()),
            Err(RunError::OutputTooLarge) => Err("ffmpeg wrote too much output".into()),
        };
        if result.is_err() {
            let _ = fs::remove_file(out);
        }
        result
    }
}

/// FFmpeg 빌드에 있는 인코더 이름들(`ffmpeg -encoders`). 내보내기 형식을 고를 수 있는지 본다.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Encoders(Vec<String>);

impl Encoders {
    /// `ffmpeg -encoders`의 목록에서 읽는다. 각 줄은 " V....D libx264   설명" 형태다.
    pub fn parse(listing: &str) -> Self {
        Self(
            listing
                .lines()
                .filter_map(|line| line.split_whitespace().nth(1))
                .map(str::to_string)
                .collect(),
        )
    }

    pub fn has(&self, name: &str) -> bool {
        self.0.iter().any(|e| e == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_tools_are_reported_by_name() {
        let empty = tempfile::tempdir().unwrap();
        let err = FfmpegTools::locate_in(&[empty.path().to_path_buf()]).unwrap_err();
        assert_eq!(err, ToolError::NotFound { tool: "ffmpeg" });
        assert_eq!(
            FfmpegTools::locate_in(&[]).unwrap_err(),
            ToolError::NotFound { tool: "ffmpeg" }
        );
    }

    #[test]
    fn ffprobe_is_required_too() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(format!("ffmpeg{}", env::consts::EXE_SUFFIX)), b"").unwrap();
        let err = FfmpegTools::locate_in(&[dir.path().to_path_buf()]).unwrap_err();
        assert_eq!(err, ToolError::NotFound { tool: "ffprobe" });
    }

    #[test]
    fn encoder_listing_is_read_by_name() {
        let encoders = Encoders::parse(
            "Encoders:\n V..... = Video\n ------\n V....D libx264              libx264 H.264\n \
             VF...D prores_ks            Apple ProRes (iCodec Pro) (codec prores)\n A....D aac                  AAC\n",
        );
        assert!(encoders.has("prores_ks") && encoders.has("aac") && encoders.has("libx264"));
        assert!(!encoders.has("dnxhd") && !encoders.has("Apple"));
    }

    #[test]
    fn a_file_that_is_not_ffmpeg_is_unusable() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("ffmpeg");
        std::fs::write(&fake, b"not a program").unwrap();
        let tools = FfmpegTools {
            ffmpeg: fake,
            ffprobe: dir.path().join("ffprobe"),
        };
        assert!(matches!(
            tools.check_encoders(),
            Err(ToolError::Unusable { tool: "ffmpeg", .. })
        ));
    }
}
