//! 파일 ▸ 프로젝트 설정(일반, 스크래치 디스크, 수집 설정). FilmCraft `crates/project/src/settings.rs`의
//! `ProjectSettings`·`ScratchDisks`·`IngestSettings`와 `crates/engine/src/project_tools.rs`
//! (`file.projectSettings.general`, `file.projectSettings.scratchDisks`), `crates/engine/src/proxies.rs`
//! (`project.ingestSettings`)를 따른다(MIT/Apache-2.0).
//!
//! 설정은 프로젝트 파일에 남고, 바꾸는 것은 되돌릴 수 있는 편집 하나다. 시간·오디오 표시 형식, 캡처 형식,
//! 세이프 영역은 FilmCraft처럼 값만 남는다. 스크래치 디스크와 수집 대상 폴더는 프로젝트 파일에 적힌 대로 쓰지
//! 않는다: 이 컴퓨터에서 고른 폴더이거나 프로젝트 폴더 안이어야 한다(화면의 `trusted_scratch`).

use serde::{Deserialize, Serialize};

/// 프로젝트 설정 ▸ 일반 ▸ 비디오 표시 형식.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TimeDisplay {
    #[default]
    Timecode,
    /// 피트 + 프레임 16mm.
    Feet16,
    /// 피트 + 프레임 35mm.
    Feet35,
    Frames,
}

impl TimeDisplay {
    pub const ALL: [TimeDisplay; 4] = [
        TimeDisplay::Timecode,
        TimeDisplay::Feet16,
        TimeDisplay::Feet35,
        TimeDisplay::Frames,
    ];
}

/// 프로젝트 설정 ▸ 일반 ▸ 캡처 형식(기록용, 테이프 캡처는 없다).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptureFormat {
    #[default]
    #[serde(rename = "DV")]
    Dv,
    #[serde(rename = "HDV")]
    Hdv,
}

/// 프로젝트 설정 ▸ 스크래치 디스크: 만들어지는 파일이 들어갈 폴더. `None`은 "프로젝트와 동일"(프로젝트 파일 옆,
/// 저장하지 않은 프로젝트는 원래 자리)이다.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ScratchDisks {
    /// 캡처 및 생성한 미디어: 보이스오버 녹음, 프록시(수집 대상이 없을 때).
    pub captured: Option<String>,
    /// 비디오 미리 보기(렌더 파일, `<폴더>/<프로젝트 이름>`).
    pub video_previews: Option<String>,
    /// 오디오 미리 보기(Katarina에는 오디오 렌더 파일이 없어 값만 남는다).
    pub audio_previews: Option<String>,
    /// 프로젝트 자동 저장.
    pub auto_save: Option<String>,
}

/// 수집 설정의 동작.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum IngestAction {
    /// 파일을 대상으로 복사하고(같은 파일인지 확인한 뒤) 복사본을 쓴다.
    Copy,
    /// 사전 설정의 형식으로 변환하고 변환본을 쓴다.
    Transcode,
    /// 프록시를 백그라운드에서 만들어 붙인다.
    #[default]
    CreateProxies,
    /// 복사한 뒤 복사본의 프록시를 만든다.
    CopyAndCreateProxies,
}

impl IngestAction {
    pub const ALL: [IngestAction; 4] = [
        IngestAction::Copy,
        IngestAction::Transcode,
        IngestAction::CreateProxies,
        IngestAction::CopyAndCreateProxies,
    ];
}

/// 프로젝트 설정 ▸ 수집 설정: 가져올 때 미디어에 하는 일.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct IngestSettings {
    pub enabled: bool,
    pub action: IngestAction,
    /// 복사본·변환본·프록시가 들어갈 폴더(`None`이면 미디어 옆: 프록시는 `Proxies`, 나머지는 `Ingested Media`).
    pub destination: Option<String>,
    /// 프록시·변환 사전 설정의 이름표(비면 기본값).
    pub preset: String,
}

/// 파일 ▸ 프로젝트 설정의 값.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProjectSettings {
    pub video_display: TimeDisplay,
    /// 오디오 표시 형식: 오디오 샘플(아니면 밀리초).
    pub audio_display_samples: bool,
    pub capture_format: CaptureFormat,
    /// 타이틀 세이프 영역(가로, 세로 %).
    pub title_safe: (f64, f64),
    /// 액션 세이프 영역(가로, 세로 %).
    pub action_safe: (f64, f64),
    pub scratch: ScratchDisks,
    pub ingest: IngestSettings,
}

impl Default for ProjectSettings {
    /// FilmCraft의 기본값.
    fn default() -> Self {
        Self {
            video_display: TimeDisplay::Timecode,
            audio_display_samples: true,
            capture_format: CaptureFormat::Dv,
            title_safe: (20.0, 20.0),
            action_safe: (10.0, 10.0),
            scratch: ScratchDisks::default(),
            ingest: IngestSettings::default(),
        }
    }
}

impl Eq for ProjectSettings {}

impl ProjectSettings {
    /// 받을 수 있는 값으로 맞춘다: 세이프 영역은 0–50 %, 빈 폴더 이름은 "프로젝트와 동일"이다.
    pub fn clamped(mut self) -> Self {
        let pct = |v: f64| if v.is_finite() { v.clamp(0.0, 50.0) } else { 0.0 };
        self.title_safe = (pct(self.title_safe.0), pct(self.title_safe.1));
        self.action_safe = (pct(self.action_safe.0), pct(self.action_safe.1));
        let tidy = |d: &mut Option<String>| {
            if d.as_deref().is_some_and(|s| s.trim().is_empty()) {
                *d = None;
            }
        };
        tidy(&mut self.scratch.captured);
        tidy(&mut self.scratch.video_previews);
        tidy(&mut self.scratch.audio_previews);
        tidy(&mut self.scratch.auto_save);
        tidy(&mut self.ingest.destination);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_old_files_read_the_same() {
        let read: ProjectSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(read, ProjectSettings::default());
        let partial: ProjectSettings =
            serde_json::from_str(r#"{"videoDisplay":"frames","captureFormat":"HDV","ingest":{"enabled":true}}"#)
                .unwrap();
        assert_eq!(partial.video_display, TimeDisplay::Frames);
        assert_eq!(partial.capture_format, CaptureFormat::Hdv);
        assert!(partial.ingest.enabled);
        assert_eq!(partial.ingest.action, IngestAction::CreateProxies);
        assert_eq!(partial.title_safe, (20.0, 20.0));
    }

    #[test]
    fn values_are_clamped_and_blank_folders_mean_same_as_project() {
        let mut s = ProjectSettings {
            title_safe: (80.0, f64::NAN),
            action_safe: (-3.0, 12.5),
            ..ProjectSettings::default()
        };
        s.scratch.captured = Some("  ".into());
        s.ingest.destination = Some(String::new());
        let s = s.clamped();
        assert_eq!(s.title_safe, (50.0, 0.0));
        assert_eq!(s.action_safe, (0.0, 12.5));
        assert_eq!(s.scratch.captured, None);
        assert_eq!(s.ingest.destination, None);
    }
}
