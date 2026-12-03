//! 사용자에게 보여 주는 문구와 시간 표기.
//!
//! 코어·미디어·내보내기 계층은 구조화된 오류만 돌려주고, 사람이 읽을 문장은 여기서 만든다.

use katarina_core::{FrameRate, MediaNotice};
use katarina_export::ExportError;
use katarina_media::{ProbeError, ToolError, Unsupported};

/// 프레임 위치를 `분:초.밀리초`로 표기한다. 1시간 이상이면 `시:분:초.밀리초`.
pub fn timecode(frame: i64, rate: FrameRate) -> String {
    let millis = rate.frame_to_units(frame.max(0), 1000);
    let (hours, minutes, seconds, millis) = (
        millis / 3_600_000,
        millis / 60_000 % 60,
        millis / 1000 % 60,
        millis % 1000,
    );
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}.{millis:03}")
    } else {
        format!("{minutes:02}:{seconds:02}.{millis:03}")
    }
}

/// 프레임레이트 표기. 정수가 아니면 소수 둘째 자리까지와 원래 분수를 함께 보여 준다.
pub fn frame_rate(rate: FrameRate) -> String {
    if rate.den() == 1 {
        format!("{} fps", rate.num())
    } else {
        format!("{:.2} fps ({}/{})", rate.as_f64(), rate.num(), rate.den())
    }
}

pub fn notice(notice: &MediaNotice) -> String {
    match notice {
        MediaNotice::ExtraAudioStreamsIgnored { ignored } => {
            format!("오디오 트랙이 여러 개입니다. 첫 번째만 사용합니다(나머지 {ignored}개 무시).")
        }
        MediaNotice::VideoStartsLate { millis } => {
            format!("영상이 {millis}ms 늦게 시작합니다. 앞부분은 첫 프레임으로 채웁니다.")
        }
        MediaNotice::AudioStartsLate { millis } => {
            format!("오디오가 {millis}ms 늦게 시작합니다. 앞부분은 무음입니다.")
        }
    }
}

fn unsupported(reason: &Unsupported) -> String {
    match reason {
        Unsupported::Container(name) => format!("MP4 파일이 아닙니다({name})."),
        Unsupported::NoVideo => "영상 스트림이 없습니다.".to_string(),
        Unsupported::VideoCodec(name) => format!("H.264 영상만 지원합니다(이 파일: {name})."),
        Unsupported::PixelFormat(name) => format!("8비트 4:2:0 영상만 지원합니다(이 파일: {name})."),
        Unsupported::Hdr(transfer) => format!("HDR 영상은 아직 지원하지 않습니다({transfer})."),
        Unsupported::FrameRate(rate) => format!("프레임레이트를 알 수 없거나 지원 범위(1~240fps) 밖입니다({rate})."),
        Unsupported::VariableFrameRate { nominal, average } => {
            format!("가변 프레임레이트 영상은 아직 지원하지 않습니다(명목 {nominal}, 평균 {average}).")
        }
        Unsupported::Rotated(degrees) => format!("회전 정보({degrees}°)가 있는 영상은 아직 지원하지 않습니다."),
        Unsupported::Interlaced(order) => format!("인터레이스 영상은 지원하지 않습니다({order})."),
        Unsupported::NonSquarePixels(sar) => format!("픽셀이 정사각형이 아닌 영상은 지원하지 않습니다({sar})."),
        Unsupported::TooLarge { width, height } => {
            format!("해상도가 너무 큽니다({width}×{height}). 4K까지 지원합니다.")
        }
        Unsupported::Dimensions { width, height } => format!("지원하지 않는 해상도입니다({width}×{height})."),
        Unsupported::Duration => "영상 길이를 알 수 없거나 0입니다.".to_string(),
        Unsupported::AudioCodec(name) => format!("AAC 오디오만 지원합니다(이 파일: {name})."),
        Unsupported::AudioFormat => "오디오 형식을 알 수 없습니다.".to_string(),
    }
}

pub fn tool_error(error: &ToolError) -> String {
    match error {
        ToolError::NotFound { tool } => format!("{tool}를 찾을 수 없습니다."),
        ToolError::Unusable { tool, .. } => format!("{tool}를 실행할 수 없습니다."),
        ToolError::MissingEncoder { encoder } => {
            format!("설치된 FFmpeg에 {encoder} 인코더가 없어 MP4로 내보낼 수 없습니다.")
        }
    }
}

/// FFmpeg를 준비하는 방법.
pub fn ffmpeg_install_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        "터미널에서 `brew install ffmpeg`로 설치한 뒤 [다시 확인]을 누르세요."
    } else if cfg!(target_os = "windows") {
        "명령 프롬프트에서 `winget install Gyan.FFmpeg`로 설치하고 앱을 다시 실행하세요."
    } else {
        "ffmpeg와 ffprobe를 설치해 PATH에 두거나 KATARINA_FFMPEG_DIR로 폴더를 지정하세요."
    }
}

pub fn probe_error(error: &ProbeError) -> String {
    match error {
        ProbeError::NotFound(path) => format!("파일을 찾을 수 없습니다: {}", path.display()),
        ProbeError::NotAFile(path) => format!("파일이 아닙니다: {}", path.display()),
        ProbeError::Tool(tool) => tool_error(tool),
        ProbeError::Unreadable { .. } => "영상 파일을 읽을 수 없습니다. 손상됐거나 영상이 아닙니다.".to_string(),
        ProbeError::TimedOut => {
            "영상 확인이 제한 시간 안에 끝나지 않았습니다. 파일이 있는 드라이브가 응답하는지 확인하세요.".to_string()
        }
        ProbeError::Cancelled => "영상 확인을 취소했습니다.".to_string(),
        ProbeError::Unsupported(reasons) => {
            let list: Vec<String> = reasons.iter().map(unsupported).collect();
            format!("이 영상은 가져올 수 없습니다. {}", list.join(" "))
        }
    }
}

pub fn export_error(error: &ExportError) -> String {
    match error {
        ExportError::NothingToExport => "내보낼 클립이 없습니다.".to_string(),
        ExportError::DestinationIsSource(_) => {
            "원본 영상 위에는 저장할 수 없습니다. 다른 이름을 선택하세요.".to_string()
        }
        ExportError::DestinationExists(path) => format!(
            "같은 이름의 파일이 이미 있어 덮어쓰지 않았습니다. 다른 이름을 선택하세요: {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        ),
        ExportError::FolderMissing(_) => "저장할 폴더가 없습니다.".to_string(),
        ExportError::FolderNotWritable { .. } => "저장할 폴더에 쓸 수 없습니다. 다른 위치를 선택하세요.".to_string(),
        ExportError::SourceMissing(path) => format!("원본 영상을 찾을 수 없습니다: {}", path.display()),
        ExportError::FfmpegUnavailable(_) => "FFmpeg를 실행할 수 없어 내보내지 못했습니다.".to_string(),
        ExportError::EncodingFailed(_) => "내보내는 중 오류가 발생했습니다. 파일은 만들어지지 않았습니다.".to_string(),
        ExportError::FinalizeFailed(_) => "완성된 파일을 저장 위치로 옮기지 못했습니다.".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timecode_uses_exact_frame_times() {
        let fps30 = FrameRate::new(30, 1).unwrap();
        assert_eq!(timecode(0, fps30), "00:00.000");
        assert_eq!(timecode(120, fps30), "00:04.000");
        assert_eq!(timecode(1, fps30), "00:00.033");
        assert_eq!(timecode(30 * 61 + 15, fps30), "01:01.500");
        assert_eq!(timecode(30 * 3600, fps30), "1:00:00.000");
        // 29.97fps의 30000프레임은 1000초가 아니라 1001초다.
        let ntsc = FrameRate::new(30000, 1001).unwrap();
        assert_eq!(timecode(30000, ntsc), "16:41.000");
        assert_eq!(timecode(-5, ntsc), "00:00.000");
    }

    #[test]
    fn frame_rate_keeps_the_fraction_visible() {
        assert_eq!(frame_rate(FrameRate::new(30, 1).unwrap()), "30 fps");
        assert_eq!(
            frame_rate(FrameRate::new(30000, 1001).unwrap()),
            "29.97 fps (30000/1001)"
        );
    }

    #[test]
    fn unsupported_inputs_list_every_reason() {
        let error = ProbeError::Unsupported(vec![Unsupported::VideoCodec("hevc".into()), Unsupported::Rotated(90)]);
        let message = probe_error(&error);
        assert!(message.contains("H.264 영상만 지원합니다(이 파일: hevc)."), "{message}");
        assert!(message.contains("회전 정보(90°)"), "{message}");
    }
}
