//! 프레임 내보내기: 모니터에 보이는 한 프레임을 그림 파일 하나로 쓴다(FilmCraft `export/still.rs`).
//!
//! 형식은 PNG(기본), JPEG, TIFF, BMP다. PNG와 TIFF는 16비트로도 쓴다. PNG는 알파를 담고(8비트·16비트),
//! TIFF는 16비트일 때 알파를 담는다. JPEG 품질은 95다(그림 시퀀스는 90). 모두 FilmCraft와 같다.
//!
//! 파일 규칙은 내보내기 작업과 같다: 같은 폴더의 숨김 임시 파일에 쓰고, 다 되면 "없을 때만 만들기"로
//! 이름을 붙인다. 사용자가 "바꾸기"를 고른 경우에만 있는 파일을 바꾼다.

use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use katarina_core::RenderPlan;
use katarina_media::process::{Limits, RunError, command, run_limited};
use katarina_media::{FfmpegTools, hdr};

use crate::args::{ExportSettings, build_still_args};
use crate::format::Format;
use crate::job::{ExportError, Placed, exists, hard_link, place, same_file, temp_path};
use crate::overlay::Overlay;

/// 프레임 내보내기의 그림 형식(목록 순서는 FilmCraft와 같다).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StillFormat {
    #[default]
    Png,
    Jpeg,
    Tiff,
    Bmp,
}

impl StillFormat {
    pub const ALL: [StillFormat; 4] = [StillFormat::Png, StillFormat::Jpeg, StillFormat::Tiff, StillFormat::Bmp];

    pub fn label(self) -> &'static str {
        match self {
            StillFormat::Png => "PNG",
            StillFormat::Jpeg => "JPEG",
            StillFormat::Tiff => "TIFF",
            StillFormat::Bmp => "BMP",
        }
    }

    /// 파일 확장자. TIFF는 그림 시퀀스(.tif)와 달리 .tiff다(FilmCraft와 같다).
    pub fn extension(self) -> &'static str {
        match self {
            StillFormat::Png => "png",
            StillFormat::Jpeg => "jpg",
            StillFormat::Tiff => "tiff",
            StillFormat::Bmp => "bmp",
        }
    }

    /// 16비트로 쓸 수 있다(PNG, TIFF).
    pub fn allows_16_bit(self) -> bool {
        matches!(self, StillFormat::Png | StillFormat::Tiff)
    }

    fn format(self) -> Format {
        match self {
            StillFormat::Png => Format::Png,
            StillFormat::Jpeg => Format::Jpeg,
            StillFormat::Tiff => Format::Tiff,
            StillFormat::Bmp => Format::Bmp,
        }
    }
}

/// 프레임 내보내기 설정: 형식과 비트 심도.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Still {
    pub format: StillFormat,
    /// 16비트로 쓴다(PNG·TIFF만, 다른 형식이면 8비트).
    pub sixteen_bit: bool,
}

impl Still {
    /// 16비트로 쓴다.
    pub fn deep(&self) -> bool {
        self.sixteen_bit && self.format.allows_16_bit()
    }

    /// 알파 채널을 담는다: PNG, 16비트 TIFF.
    pub fn keeps_alpha(&self) -> bool {
        match self.format {
            StillFormat::Png => true,
            StillFormat::Tiff => self.deep(),
            StillFormat::Jpeg | StillFormat::Bmp => false,
        }
    }

    /// 그림을 그리는 내보내기 설정(그림 시퀀스 형식, 소리 없음, JPEG 품질 95).
    pub(crate) fn settings(&self, overlay: Option<Overlay>) -> ExportSettings {
        ExportSettings {
            alpha: self.keeps_alpha(),
            quality: 95,
            export_audio: false,
            overlay,
            ..ExportSettings::for_format(self.format.format())
        }
    }
}

/// `plan`의 첫 프레임을 `still` 형식으로 `destination`에 쓰고 그 경로를 돌려준다. `plan`은 그 크기 그대로
/// (시퀀스 크기나 원본 크기) 그린다. `overlay`는 얹을 자막이다. 다 될 때까지 기다리므로 UI 스레드에서
/// 부르지 않는다. `cancel`이 켜지면 FFmpeg를 끝내고 [`ExportError::Cancelled`]다(목적지는 그대로).
///
/// 목적지에 파일이 있으면 `replace`일 때만 바꾸고, 아니면 [`ExportError::DestinationExists`]로 실패한다.
pub fn export_still(
    tools: &FfmpegTools,
    plan: &RenderPlan,
    still: Still,
    overlay: Option<Overlay>,
    destination: &Path,
    replace: bool,
    cancel: &AtomicBool,
) -> Result<PathBuf, ExportError> {
    if plan.segments.is_empty() || plan.total_frames <= 0 {
        return Err(ExportError::NothingToExport);
    }
    let destination = std::path::absolute(destination).map_err(|e| ExportError::FinalizeFailed(e.to_string()))?;
    let folder = destination
        .parent()
        .filter(|p| p.is_dir())
        .map(Path::to_path_buf)
        .ok_or_else(|| ExportError::FolderMissing(destination.clone()))?;
    for asset in plan.media() {
        if !asset.info.path.is_file() {
            return Err(ExportError::SourceMissing(asset.info.path.clone()));
        }
        if same_file(&asset.info.path, &destination) {
            return Err(ExportError::DestinationIsSource(destination));
        }
    }
    if !replace && exists(&destination) {
        return Err(ExportError::DestinationExists(destination));
    }
    katarina_media::analysis::prepare_until(tools, plan, &|| false);
    let lut_dir = hdr::prepare_plan(plan)
        .map_err(|e| ExportError::EncodingFailed(format!("could not write the HDR conversion table: {e}")))?;
    // 임시 파일을 직접 새로 만들어 폴더에 쓸 수 있는지 확인한다(기존 파일은 건드릴 수 없다).
    let temp = temp_path(&folder);
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|e| ExportError::FolderNotWritable {
            folder: folder.clone(),
            detail: e.to_string(),
        })?;
    let mut cmd = command(&tools.ffmpeg);
    cmd.args(build_still_args(plan, still, overlay, &temp));
    if let Some(dir) = &lut_dir {
        cmd.current_dir(dir);
    }
    // 복잡한 그래프는 한 프레임도 오래 걸릴 수 있으므로 시간 제한은 두지 않고 취소로 멈춘다.
    let limits = Limits {
        timeout: Duration::MAX,
        max_stdout: 64 * 1024,
        cancel,
    };
    let result = match run_limited(&mut cmd, limits) {
        Err(RunError::Cancelled) => Err(ExportError::Cancelled),
        Err(RunError::Spawn(e)) => Err(ExportError::FfmpegUnavailable(e.to_string())),
        Err(e @ (RunError::TimedOut | RunError::OutputTooLarge)) => Err(ExportError::EncodingFailed(format!("{e:?}"))),
        Ok(out) if !out.status.success() => Err(ExportError::EncodingFailed(out.stderr.trim().to_string())),
        Ok(_) if fs::metadata(&temp).is_ok_and(|m| m.len() > 0) => {
            if replace {
                // 사용자가 바꾸기를 골랐다: 이때만 있는 파일을 바꾼다.
                fs::rename(&temp, &destination).map_err(|e| ExportError::FinalizeFailed(e.to_string()))
            } else {
                place(&temp, &destination, &AtomicBool::new(false), hard_link).map(|_: Placed| ())
            }
        }
        Ok(_) => Err(ExportError::EncodingFailed("ffmpeg wrote an empty file".into())),
    };
    let _ = fs::remove_file(&temp);
    if let Err(ExportError::EncodingFailed(log)) = &result {
        log::warn!("frame export failed: {log}");
    }
    result.map(|()| destination)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_follow_filmcraft() {
        let names: Vec<(&str, &str, bool)> = StillFormat::ALL
            .iter()
            .map(|f| (f.label(), f.extension(), f.allows_16_bit()))
            .collect();
        assert_eq!(
            names,
            [
                ("PNG", "png", true),
                ("JPEG", "jpg", false),
                ("TIFF", "tiff", true),
                ("BMP", "bmp", false)
            ]
        );
        let png = Still::default();
        assert!(png.keeps_alpha() && !png.deep());
        let tiff = |sixteen_bit| Still {
            format: StillFormat::Tiff,
            sixteen_bit,
        };
        assert!(!tiff(false).keeps_alpha() && tiff(true).keeps_alpha());
        // JPEG·BMP는 16비트를 골라도 8비트다.
        let jpeg = Still {
            format: StillFormat::Jpeg,
            sixteen_bit: true,
        };
        assert!(!jpeg.deep() && !jpeg.keeps_alpha());
        assert_eq!(jpeg.settings(None).quality, 95);
    }
}
