//! 사용자에게 보여 주는 문구와 시간 표기.
//!
//! 코어·미디어·내보내기 계층은 구조화된 오류만 돌려주고, 사람이 읽을 문장은 여기서 만든다.

use katarina_core::{EditError, FrameRate, Hdr, MediaNotice, ProjectFileError};
use katarina_export::ExportError;
use katarina_i18n::{t, tf};
use katarina_media::{ProbeError, ToolError, Unsupported};

/// 편집기 타임코드 `시:분:초:프레임`. 29.97·59.94fps는 프리미어처럼 드롭 프레임
/// 표기(`시;분;초;프레임`이 아니라 마지막 구분자만 `;`)를 쓴다.
pub fn smpte(frame: i64, rate: FrameRate) -> String {
    let frame = frame.max(0);
    let nominal = (rate.as_f64().round() as i64).max(1);
    let drop = match (rate.num(), rate.den()) {
        (30000, 1001) => 2,
        (60000, 1001) => 4,
        _ => 0,
    };
    let mut f = frame;
    if drop > 0 {
        // 10분마다를 뺀 매분 처음 `drop`개의 번호를 건너뛴다.
        let per_10_minutes = nominal * 600 - drop * 9;
        let per_minute = nominal * 60 - drop;
        let (tens, rest) = (f / per_10_minutes, f % per_10_minutes);
        f += drop * 9 * tens;
        if rest >= drop {
            f += drop * ((rest - drop) / per_minute);
        }
    }
    let (hours, minutes, seconds, frames) = (
        f / (nominal * 3600),
        f / (nominal * 60) % 60,
        f / nominal % 60,
        f % nominal,
    );
    let separator = if drop > 0 { ';' } else { ':' };
    format!("{hours:02}:{minutes:02}:{seconds:02}{separator}{frames:02}")
}

/// SMPTE 타임코드(`시:분:초:프레임`, 드롭 프레임은 `;`)를 프레임 수로([`smpte`]의 반대). 앞자리를 줄여 쓰면
/// 0으로 친다(예: `2:15`는 2초 15프레임). 숫자가 아니거나 프레임이 한 초를 넘으면 `None`.
pub fn parse_smpte(text: &str, rate: FrameRate) -> Option<i64> {
    let nominal = (rate.as_f64().round() as i64).max(1);
    let drop = match (rate.num(), rate.den()) {
        (30000, 1001) => 2,
        (60000, 1001) => 4,
        _ => 0,
    };
    let parts: Vec<i64> = text
        .trim()
        .split([':', ';', '.'])
        .map(|p| p.trim().parse::<i64>().ok().filter(|v| *v >= 0))
        .collect::<Option<_>>()?;
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    let mut all = [0i64; 4];
    all[4 - parts.len()..].copy_from_slice(&parts);
    let [hours, minutes, seconds, frames] = all;
    if frames >= nominal {
        return None;
    }
    let numbered = ((hours * 60 + minutes) * 60 + seconds) * nominal + frames;
    // 드롭 프레임: 10분마다를 뺀 매분 처음 `drop`개의 번호는 건너뛴 번호다.
    let total_minutes = hours * 60 + minutes;
    Some(numbered - drop * (total_minutes - total_minutes / 10))
}

/// 숫자 칸에 친 계산(`1.5*2`, `(1+2)*-3`): 사칙 연산과 괄호, 부호(FilmCraft `widgets.rs`의 숫자 칸과 같다).
/// 끝에 붙은 단위(`dB`, `%`)는 무시한다. 계산이 아니면 `None`(값은 그대로 남는다).
pub fn calc(text: &str) -> Option<f64> {
    /// 덧셈·뺄셈 > 곱셈·나눗셈 > 부호 > 숫자·괄호 순으로 읽는다.
    fn sum(s: &mut &[u8]) -> Option<f64> {
        let mut v = product(s)?;
        while let Some(&op @ (b'+' | b'-')) = s.first() {
            *s = &s[1..];
            let r = product(s)?;
            v = if op == b'+' { v + r } else { v - r };
        }
        Some(v)
    }
    fn product(s: &mut &[u8]) -> Option<f64> {
        let mut v = unary(s)?;
        while let Some(&op @ (b'*' | b'/')) = s.first() {
            *s = &s[1..];
            let r = unary(s)?;
            v = if op == b'*' { v * r } else { v / r };
        }
        Some(v)
    }
    fn unary(s: &mut &[u8]) -> Option<f64> {
        match s.first()? {
            b'-' => {
                *s = &s[1..];
                Some(-unary(s)?)
            }
            b'+' => {
                *s = &s[1..];
                unary(s)
            }
            b'(' => {
                *s = &s[1..];
                let v = sum(s)?;
                (s.first() == Some(&b')')).then(|| *s = &s[1..])?;
                Some(v)
            }
            _ => {
                let len = s.iter().take_while(|c| c.is_ascii_digit() || **c == b'.').count();
                let v = std::str::from_utf8(&s[..len]).ok()?.parse::<f64>().ok()?;
                *s = &s[len..];
                Some(v)
            }
        }
    }
    let text = text.trim().trim_end_matches(['%']).trim_end_matches("dB").trim();
    let compact: Vec<u8> = text.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    let mut rest = compact.as_slice();
    let value = sum(&mut rest)?;
    (rest.is_empty() && value.is_finite()).then_some(value)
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
            tf!(
                "오디오 트랙이 여러 개입니다. 첫 번째만 사용합니다(나머지 {ignored}개 무시).",
                ignored
            )
        }
        MediaNotice::VideoStartsLate { millis } => {
            tf!(
                "영상이 {millis}ms 늦게 시작합니다. 앞부분은 첫 프레임으로 채웁니다.",
                millis
            )
        }
        MediaNotice::AudioStartsLate { millis } => {
            tf!("오디오가 {millis}ms 늦게 시작합니다. 앞부분은 무음입니다.", millis)
        }
        MediaNotice::Rotated { degrees } => tf!("회전 정보({degrees}°)대로 돌려서 씁니다.", degrees),
        MediaNotice::ToneMapped {
            hdr: Hdr::Hlg | Hdr::HlgBt2446,
        } => t!("HDR(HLG) 영상입니다. SDR로 바꿔서 씁니다.").to_string(),
        MediaNotice::ToneMapped {
            hdr: Hdr::Pq { peak_nits },
        } => tf!(
            "HDR(PQ, 최대 {peak_nits}nit) 영상입니다. SDR로 바꿔서 씁니다.",
            peak_nits
        ),
        // 파일을 읽을 때는 생기지 않는다(푸티지 해석으로만 고른다).
        MediaNotice::ToneMapped {
            hdr: Hdr::Space(space) | Hdr::Unmapped(space),
        } => tf!("{space} 영상입니다. SDR로 바꿔서 씁니다.", space = space.label()),
        MediaNotice::VariableFrameRate { average } => tf!(
            "프레임 간격이 일정하지 않은 영상입니다(평균 {rate}). 표시된 프레임레이트에 맞춰 씁니다.",
            rate = frame_rate(*average)
        ),
    }
}

fn unsupported(reason: &Unsupported) -> String {
    match reason {
        Unsupported::Container(name) => tf!("지원하지 않는 파일 형식입니다({name}).", name),
        Unsupported::NoStreams => t!("영상이나 소리가 없습니다.").to_string(),
        Unsupported::VideoCodec(name) => tf!("지원하지 않는 영상 코덱입니다({name}).", name),
        Unsupported::PixelFormat => t!("영상의 픽셀 형식을 알 수 없습니다.").to_string(),
        Unsupported::FrameRate(rate) => tf!(
            "프레임레이트를 알 수 없거나 지원 범위(1~240fps) 밖입니다({rate}).",
            rate
        ),
        Unsupported::Rotated(degrees) => tf!("직각이 아닌 회전 정보({degrees}°)는 지원하지 않습니다.", degrees),
        Unsupported::TooLarge { width, height } => {
            tf!(
                "해상도가 너무 큽니다({width}×{height}). 8K까지 지원합니다.",
                width,
                height
            )
        }
        Unsupported::Dimensions { width, height } => {
            tf!("지원하지 않는 해상도입니다({width}×{height}).", width, height)
        }
        Unsupported::Duration => t!("영상 길이를 알 수 없거나 0입니다.").to_string(),
        Unsupported::AudioCodec(name) => tf!("지원하지 않는 오디오 코덱입니다({name}).", name),
        Unsupported::AudioFormat => t!("오디오 형식을 알 수 없습니다.").to_string(),
        Unsupported::NotNumbered => {
            t!("번호가 붙은 사진 파일이 아니라 이미지 시퀀스로 가져올 수 없습니다.").to_string()
        }
    }
}

pub fn tool_error(error: &ToolError) -> String {
    match error {
        ToolError::NotFound { tool } => tf!("{tool}를 찾을 수 없습니다.", tool),
        ToolError::Unusable { tool, .. } => tf!("{tool}를 실행할 수 없습니다.", tool),
        ToolError::MissingEncoder { encoder } => {
            tf!(
                "설치된 FFmpeg에 {encoder} 인코더가 없어 MP4로 내보낼 수 없습니다.",
                encoder
            )
        }
    }
}

/// FFmpeg를 준비하는 방법.
pub fn ffmpeg_install_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        t!("터미널에서 `brew install ffmpeg`로 설치한 뒤 [다시 확인]을 누르세요.")
    } else if cfg!(target_os = "windows") {
        t!("명령 프롬프트에서 `winget install Gyan.FFmpeg`로 설치하고 앱을 다시 실행하세요.")
    } else {
        t!("ffmpeg와 ffprobe를 설치해 PATH에 두거나 KATARINA_FFMPEG_DIR로 폴더를 지정하세요.")
    }
}

pub fn probe_error(error: &ProbeError) -> String {
    match error {
        ProbeError::NotFound(path) => tf!("파일을 찾을 수 없습니다: {path}", path = path.display()),
        ProbeError::NotAFile(path) => tf!("파일이 아닙니다: {path}", path = path.display()),
        ProbeError::Tool(tool) => tool_error(tool),
        ProbeError::Unreadable { .. } => t!("영상 파일을 읽을 수 없습니다. 손상됐거나 영상이 아닙니다.").to_string(),
        ProbeError::TimedOut => {
            t!("영상 확인이 제한 시간 안에 끝나지 않았습니다. 파일이 있는 드라이브가 응답하는지 확인하세요.")
                .to_string()
        }
        ProbeError::Cancelled => t!("영상 확인을 취소했습니다.").to_string(),
        ProbeError::Unsupported(reasons) => {
            let list: Vec<String> = reasons.iter().map(unsupported).collect();
            tf!("이 영상은 가져올 수 없습니다. {reasons}", reasons = list.join(" "))
        }
    }
}

/// 사용자에게 알릴 편집 실패. 단추가 꺼져 있어 일어날 수 없거나 알릴 필요가 없는 실패는 `None`.
pub fn edit_error(error: &EditError) -> Option<String> {
    Some(match error {
        EditError::Blocked(_) => t!("다른 트랙의 클립과 겹쳐 당길 수 없습니다.").into(),
        EditError::TrackLocked(_) => t!("잠긴 트랙은 편집할 수 없습니다.").into(),
        EditError::IntroOutroTooLong => t!("인트로와 아웃트로가 그래픽보다 깁니다.").into(),
        EditError::EmptyFontName => t!("글꼴 이름이 비어 있습니다.").into(),
        EditError::PlayheadBeforeClip => t!("재생 헤드가 고른 클립의 시작이나 그 앞에 있습니다.").into(),
        EditError::NoReplacementMedia => t!("고른 클립에 맞는 영상이나 소리가 바꿀 클립에 없습니다.").into(),
        EditError::NotEnoughMedia => t!("소스 모니터의 재생 헤드 앞에 프레임을 맞출 만큼의 원본이 없습니다.").into(),
        EditError::MediaTooShort => t!("원본이 클립보다 짧아 프레임 고정을 풀 수 없습니다.").into(),
        EditError::BadSubclip => t!("하위 클립은 동영상이나 소리 파일 항목으로만 만들고 고칠 수 있습니다.").into(),
        EditError::NoClipAtPlayhead => t!("대상 트랙의 재생 헤드 아래에 클립이 없습니다.").into(),
        EditError::TrackOccupied => t!("그 트랙의 그 자리는 비어 있지 않습니다.").into(),
        EditError::AlreadySourceGraphic => t!("이미 소스 그래픽입니다.").into(),
        EditError::NoAudio => t!("고른 클립 가운데 소리가 있는 오디오 클립이 없습니다.").into(),
        EditError::EmptyName => t!("이름을 입력하세요.").into(),
        EditError::EmptySearch => t!("찾을 글자를 입력하세요.").into(),
        EditError::BinInsideItself => t!("빈을 자기 자신이나 그 안의 빈으로 옮길 수 없습니다.").into(),
        EditError::BadChannels { channels } => {
            tf!(
                "오디오 클립마다 채널 1–{channels} 가운데 하나 이상을 고르세요.",
                channels
            )
        }
        EditError::NoKeyframe => t!("그 자리에 키프레임이 없습니다.").into(),
        EditError::BadMarker => t!("마커 시간이나 길이가 소스 또는 지원 범위를 벗어났습니다.").into(),
        EditError::NoUnnumberedMarkers => t!("시퀀스에 번호 없는 마커가 없습니다.").into(),
        EditError::BadTimecode => t!("타임코드는 시:분:초:프레임으로 입력하세요.").into(),
        EditError::NoAudioType => t!("오디오 유형이 없는 클립입니다. 먼저 오디오 유형을 지정하세요.").into(),
        EditError::UnknownPreset => t!("그런 사전 설정이 없습니다.").into(),
        EditError::NothingToMatch => t!("선택 항목에 오디오 유형이 있고 소리가 들리는 클립이 없습니다.").into(),
        EditError::NotDucked => t!("음악이나 앰비언스 클립을 선택하세요(더킹은 이 유형에만 적용됩니다).").into(),
        EditError::NoRoomToRemix => t!("리믹스한 클립이 트랙의 다음 클립과 겹칩니다. 뒤를 비우고 다시 하세요.").into(),
        EditError::NotRemixed => t!("리믹스한 클립이 아닙니다.").into(),
        EditError::KeyframeOutsideClip => t!("키프레임을 클립 밖으로 옮길 수 없습니다.").into(),
        EditError::NoKeyframeTarget => t!("복사한 키프레임을 붙일 속성이 고른 클립에 없습니다.").into(),
        EditError::NotRemappable => {
            t!("시간 다시 매기기는 속도/지속 시간을 바꾸지 않은 영상 클립에만 쓸 수 있습니다.").into()
        }
        EditError::Remapped => t!("시간 다시 매기기를 쓰는 클립은 속도/지속 시간을 바꿀 수 없습니다.").into(),
        EditError::NotMulticam => {
            t!("멀티 카메라 클립이 없습니다. 멀티 카메라 소스 시퀀스를 놓은 클립을 고르세요.").into()
        }
        EditError::NoSuchCamera => t!("멀티 카메라 소스 시퀀스에 그 카메라가 없습니다.").into(),
        EditError::NoCameraClips => {
            t!("멀티 카메라 소스 시퀀스는 영상이 있는 클립으로 만듭니다. 프로젝트 패널에서 영상 클립을 고르세요.")
                .into()
        }
        EditError::NotMergeable => tf!(
            "클립 병합은 영상 클립 하나와 소리만 있는 클립 1–{n}개로 합니다.",
            n = katarina_core::MAX_MERGED_AUDIO
        ),
        EditError::NotFlattenable => {
            t!("속도를 바꾸었거나 프레임 레이트가 다른 멀티 카메라 클립은 펼칠 수 없습니다.").into()
        }
        EditError::NoSyncPoint => {
            t!("동기화 지점을 찾지 못한 클립이 있습니다(타임코드나 클립 마커가 없거나, 속도를 바꾼 클립입니다).").into()
        }
        EditError::NothingToSync => t!("동기화할 클립을 둘 이상 고르세요(연결된 영상과 소리는 하나로 셉니다).").into(),
        EditError::NoTargetTrack => t!("대상 트랙이 없습니다. 트랙 헤더에서 대상을 켜세요.").into(),
        EditError::NoSourcePatch => t!("소스를 놓을 트랙이 없습니다. 트랙 헤더 왼쪽에서 소스 패치를 켜세요.").into(),
        EditError::SourceRange(_) => t!("원본보다 긴 구간은 넣을 수 없습니다.").into(),
        EditError::NestsItself => t!("시퀀스를 자기 자신 안에 중첩할 수 없습니다.").into(),
        EditError::NoClipForEffect => {
            t!("효과를 적용할 클립을 고르세요. 비디오 효과는 영상 클립에, 오디오 효과는 소리 클립에 적용됩니다.").into()
        }
        EditError::NoTracks => t!("지울 트랙이 없습니다. 비디오와 오디오 트랙은 하나씩 남습니다.").into(),
        EditError::NoEditPoint => {
            t!("전환을 놓을 편집점이 없습니다. 재생 헤드를 대상 트랙의 클립 경계에 두거나 클립을 고르세요.").into()
        }
        _ => return None,
    })
}

pub fn project_read_error(error: &crate::project_file::ReadError) -> String {
    use crate::project_file::ReadError;
    match error {
        ReadError::Io(e) => tf!("프로젝트 파일을 열 수 없습니다: {e}", e),
        ReadError::Format(ProjectFileError::NotAProject) => t!("Katarina 프로젝트 파일이 아닙니다.").into(),
        ReadError::Format(ProjectFileError::NewerVersion(_)) => {
            t!("더 새 버전의 Katarina로 만든 프로젝트입니다. Katarina를 업데이트하세요.").into()
        }
        ReadError::Format(ProjectFileError::Damaged(_)) => t!("프로젝트 파일이 손상돼 열 수 없습니다.").into(),
    }
}

pub fn export_error(error: &ExportError) -> String {
    match error {
        ExportError::NothingToExport => t!("내보낼 클립이 없습니다.").to_string(),
        ExportError::DestinationIsSource(_) => {
            t!("원본 영상 위에는 저장할 수 없습니다. 다른 이름을 선택하세요.").to_string()
        }
        ExportError::DestinationExists(path) => tf!(
            "같은 이름의 파일이 이미 있어 덮어쓰지 않았습니다. 다른 이름을 선택하세요: {name}",
            name = path.file_name().unwrap_or_default().to_string_lossy()
        ),
        ExportError::FolderMissing(_) => t!("저장할 폴더가 없습니다.").to_string(),
        ExportError::FolderNotWritable { .. } => {
            t!("저장할 폴더에 쓸 수 없습니다. 다른 위치를 선택하세요.").to_string()
        }
        ExportError::SourceMissing(path) => tf!("원본 영상을 찾을 수 없습니다: {path}", path = path.display()),
        ExportError::FfmpegUnavailable(_) => t!("FFmpeg를 실행할 수 없어 내보내지 못했습니다.").to_string(),
        ExportError::EncodingFailed(_) => {
            t!("내보내는 중 오류가 발생했습니다. 파일은 만들어지지 않았습니다.").to_string()
        }
        ExportError::FinalizeFailed(_) => t!("완성된 파일을 저장 위치로 옮기지 못했습니다.").to_string(),
        ExportError::Cancelled => t!("내보내기를 취소했습니다.").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_fields_take_calculations() {
        assert_eq!(calc("1.5*2"), Some(3.0));
        assert_eq!(calc(" (1+2)*-3 "), Some(-9.0));
        assert_eq!(calc("-6 dB"), Some(-6.0));
        assert_eq!(calc("10/4-1"), Some(1.5));
        // 계산이 아니면 값이 그대로 남는다.
        for bad in ["2*", "", "abc", "(1+2", "1/0"] {
            assert_eq!(calc(bad), None, "{bad}");
        }
    }

    #[test]
    fn smpte_timecode_counts_frames_and_drops_numbers_at_29_97() {
        let fps30 = FrameRate::new(30, 1).unwrap();
        assert_eq!(smpte(0, fps30), "00:00:00:00");
        assert_eq!(smpte(29, fps30), "00:00:00:29");
        assert_eq!(smpte(30 * 61 + 15, fps30), "00:01:01:15");
        assert_eq!(smpte(30 * 3600, fps30), "01:00:00:00");
        let fps24 = FrameRate::new(24, 1).unwrap();
        assert_eq!(smpte(24 * 10 + 23, fps24), "00:00:10:23");
        // 29.97 드롭 프레임: 1분째에 00, 01번이 없고 10분째에는 빠지지 않는다.
        let ntsc = FrameRate::new(30000, 1001).unwrap();
        assert_eq!(smpte(1799, ntsc), "00:00:59;29");
        assert_eq!(smpte(1800, ntsc), "00:01:00;02");
        assert_eq!(smpte(17982, ntsc), "00:10:00;00");
        assert_eq!(smpte(-3, ntsc), "00:00:00;00");
    }

    #[test]
    fn timecodes_parse_back_to_frames() {
        let fps30 = FrameRate::new(30, 1).unwrap();
        let ntsc = FrameRate::new(30000, 1001).unwrap();
        for rate in [fps30, ntsc] {
            for frame in [0, 1, 29, 30, 1799, 1800, 17_982, 17_983, 107_892, 200_000] {
                assert_eq!(
                    parse_smpte(&smpte(frame, rate), rate),
                    Some(frame),
                    "{frame} at {rate:?}"
                );
            }
        }
        assert_eq!(parse_smpte("2:15", fps30), Some(75));
        assert_eq!(parse_smpte("00:00:01:30", fps30), None);
        assert_eq!(parse_smpte("abc", fps30), None);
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
        let error = ProbeError::Unsupported(vec![Unsupported::VideoCodec("wmv3".into()), Unsupported::Rotated(45)]);
        let message = probe_error(&error);
        assert!(message.contains("지원하지 않는 영상 코덱입니다(wmv3)."), "{message}");
        assert!(message.contains("회전 정보(45°)"), "{message}");
    }
}
