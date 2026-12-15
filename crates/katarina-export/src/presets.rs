//! 내장 사전 설정: FilmCraft(`crates/export/src/presets.rs`)의 목록 가운데 이 FFmpeg로 만들 수 있는 형식의 것.
//! 이름, 분류, 설명은 FilmCraft의 한국어 번역이고 순서도 같다. 소리 크기 맞추기가 필요한 숏폼 사전 설정
//! (TikTok, Instagram Reels, YouTube Shorts)은 아직 없다.

use katarina_core::FrameRate;
use katarina_i18n::{t, tn};

use crate::args::ExportSettings;
use crate::format::{BitrateMode, DnxhrProfile, Format, ProResProfile, Profile, SampleSize, Scaling};

/// 처음 내보내기 화면의 사전 설정.
pub const DEFAULT_PRESET: &str = tn!("소스와 일치 – 적응형 높은 비트 전송률");

/// 이름 붙은 설정 묶음.
#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    /// 한국어 그대로인 이름(사전 설정 열쇠, 설정 파일에 남는다). 보일 때 `katarina_i18n::t_dyn`으로 옮긴다.
    pub name: &'static str,
    /// 사전 설정 목록에서 묶이는 분류(이름처럼 한국어 그대로, 보일 때 옮긴다).
    pub category: &'static str,
    /// 사전 설정 관리자와 목록의 풍선 도움말에 보이는 설명(지금 언어).
    pub description: &'static str,
    pub settings: ExportSettings,
}

/// 이름을 견주는 열쇠: 대소문자와 문장 부호를 따지지 않는다(FilmCraft와 같다. "소스와 일치 - 적응형"이
/// "소스와 일치 – 적응형"과 같다).
pub fn preset_key(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// 이름으로 찾은 내장 사전 설정([`preset_key`]로 견준다).
pub fn find_preset(name: &str) -> Option<Preset> {
    let key = preset_key(name);
    presets().into_iter().find(|p| preset_key(p.name) == key)
}

/// 내장 사전 설정(목록 순서).
pub fn presets() -> Vec<Preset> {
    let p = |name, category, description, settings| Preset {
        name,
        category,
        description,
        settings,
    };
    // 소스와 일치: 시퀀스 크기·속도, 픽셀당 `bits`비트.
    let adaptive = |bits: f64| ExportSettings {
        adaptive_bits: bits,
        ..ExportSettings::default()
    };
    // H.264 VBR 1패스, 목표와 최대(Mbps).
    let h264 = |size: (u32, u32), target: f64, max: f64| ExportSettings {
        frame_size: Some(size),
        target_mbps: Some(target),
        max_mbps: Some(max),
        ..ExportSettings::default()
    };
    let two_pass = |s: ExportSettings| ExportSettings {
        bitrate: BitrateMode::Vbr2,
        ..s
    };
    // QuickTime 전문가용: 24비트 48kHz 스테레오 PCM.
    let mov = |format: Format, set: &dyn Fn(&mut ExportSettings)| {
        let mut s = ExportSettings {
            sample_size: SampleSize::Int24,
            ..ExportSettings::for_format(format)
        };
        set(&mut s);
        s
    };
    let prores = |profile: ProResProfile, alpha: bool| {
        mov(Format::ProRes, &|s| {
            s.prores = profile;
            s.alpha = alpha;
        })
    };
    let dnxhr = |profile: DnxhrProfile| mov(Format::DnxHr, &|s| s.dnxhr = profile);
    // H.264 High 10, 시퀀스 크기, 일정한 품질(CRF), AAC 320kbps.
    let high10 = |crf: u8, all_intra: bool| ExportSettings {
        profile: Profile::High10,
        all_intra,
        bitrate: BitrateMode::Crf,
        crf,
        ..ExportSettings::default()
    };
    let audio = |format: Format, size: SampleSize| ExportSettings {
        sample_size: size,
        ..ExportSettings::for_format(format)
    };
    let (match_source, web, broadcast, sequence, gif, audio_only) = (
        tn!("소스와 일치"),
        tn!("웹 및 소셜"),
        tn!("방송"),
        tn!("이미지 시퀀스"),
        tn!("애니메이션 GIF"),
        tn!("오디오만"),
    );
    let (hd, uhd) = ((1920, 1080), (3840, 2160));
    vec![
        p(
            DEFAULT_PRESET,
            match_source,
            t!("H.264, 시퀀스 프레임 크기·속도, 비트 전송률은 프레임 크기에 맞춤(픽셀당 0.2비트)"),
            ExportSettings::default(),
        ),
        p(
            tn!("소스와 일치 – 적응형 중간 비트 전송률"),
            match_source,
            t!("H.264, 시퀀스 프레임 크기·속도, 픽셀당 0.1비트"),
            adaptive(0.1),
        ),
        p(
            tn!("소스와 일치 – 적응형 낮은 비트 전송률"),
            match_source,
            t!("H.264, 시퀀스 프레임 크기·속도, 픽셀당 0.05비트"),
            adaptive(0.05),
        ),
        p(
            tn!("고품질 1080p HD"),
            web,
            t!("H.264 1920×1080, VBR 1패스, 목표 20 Mbps, AAC 320 kbps"),
            h264(hd, 20.0, 24.0),
        ),
        p(
            tn!("고품질 2160p 4K"),
            web,
            t!("H.264 3840×2160, VBR 1패스, 목표 60 Mbps, AAC 320 kbps"),
            h264(uhd, 60.0, 72.0),
        ),
        p(
            "YouTube 1080p Full HD",
            web,
            t!("H.264 1920×1080 동영상 공유 사이트용, VBR 1패스, 16 Mbps"),
            h264(hd, 16.0, 20.0),
        ),
        p(
            "YouTube 2160p 4K Ultra HD",
            web,
            t!("H.264 3840×2160 동영상 공유 사이트용, VBR 1패스, 45 Mbps"),
            h264(uhd, 45.0, 54.0),
        ),
        p(
            "Vimeo 1080p Full HD",
            web,
            t!("H.264 1920×1080, VBR 2패스, 18 Mbps"),
            two_pass(h264(hd, 18.0, 24.0)),
        ),
        p(
            "Vimeo 2160p 4K Ultra HD",
            web,
            t!("H.264 3840×2160, VBR 2패스, 50 Mbps"),
            two_pass(h264(uhd, 50.0, 65.0)),
        ),
        p(
            tn!("소셜 세로 1080×1920"),
            web,
            t!("H.264 9:16 세로, 숏폼 소셜 비디오용, 채우기 비율, 12 Mbps"),
            ExportSettings {
                scaling: Scaling::Fill,
                ..h264((1080, 1920), 12.0, 16.0)
            },
        ),
        p(
            "Apple ProRes 422 HQ",
            broadcast,
            t!("QuickTime, ProRes 422 HQ, 24비트 48 kHz PCM"),
            prores(ProResProfile::Hq, false),
        ),
        p(
            "Apple ProRes 422",
            broadcast,
            t!("QuickTime, ProRes 422, 24비트 48 kHz PCM"),
            prores(ProResProfile::Standard, false),
        ),
        p(
            "Apple ProRes 422 LT",
            broadcast,
            t!("QuickTime, ProRes 422 LT, 24비트 48 kHz PCM"),
            prores(ProResProfile::Lt, false),
        ),
        p(
            "Apple ProRes 422 Proxy",
            broadcast,
            t!("QuickTime, ProRes 422 Proxy, 24비트 48 kHz PCM"),
            prores(ProResProfile::Proxy, false),
        ),
        p(
            "Apple ProRes 4444",
            broadcast,
            t!("QuickTime, ProRes 4444 (4:4:4), 24비트 48 kHz PCM"),
            prores(ProResProfile::P4444, false),
        ),
        p(
            tn!("Apple ProRes 4444(알파 포함)"),
            broadcast,
            t!("QuickTime, ProRes 4444 (4:4:4) 알파 채널 포함, 24비트 48 kHz PCM"),
            prores(ProResProfile::P4444, true),
        ),
        p(
            "Apple ProRes 4444 XQ",
            broadcast,
            t!("QuickTime, ProRes 4444 XQ (4:4:4), 24비트 48 kHz PCM"),
            prores(ProResProfile::P4444Xq, false),
        ),
        p(
            "Avid DNxHR HQ",
            broadcast,
            t!("QuickTime, DNxHR HQ (8비트 4:2:2), 24비트 48 kHz PCM"),
            dnxhr(DnxhrProfile::Hq),
        ),
        p(
            "Avid DNxHR SQ",
            broadcast,
            t!("QuickTime, DNxHR SQ (8비트 4:2:2), 24비트 48 kHz PCM"),
            dnxhr(DnxhrProfile::Sq),
        ),
        p(
            "Avid DNxHR LB",
            broadcast,
            t!("QuickTime, DNxHR LB (8비트 4:2:2), 24비트 48 kHz PCM"),
            dnxhr(DnxhrProfile::Lb),
        ),
        p(
            tn!("H.264 High 10 마스터"),
            broadcast,
            t!("H.264 High 10 (10비트 4:2:0), 시퀀스 크기, 고정 품질 CRF 16, AAC 320 kbps, 10비트 마스터"),
            high10(16, false),
        ),
        p(
            "H.264 High 10 Intra",
            broadcast,
            t!(
                "H.264 High 10 Intra (10비트 4:2:0, 모든 프레임이 키프레임), CRF 12, AAC 320 kbps, 편집하기 쉬운 중간 파일"
            ),
            high10(12, true),
        ),
        p(
            tn!("PNG 시퀀스"),
            sequence,
            t!("시퀀스 프레임 크기의 번호 매긴 PNG 스틸"),
            ExportSettings::for_format(Format::Png),
        ),
        p(
            tn!("TIFF 시퀀스"),
            sequence,
            t!("번호 매긴 TIFF 스틸 (RGB, 8비트)"),
            ExportSettings::for_format(Format::Tiff),
        ),
        p(
            tn!("BMP 시퀀스"),
            sequence,
            t!("번호 매긴 BMP 스틸 (24비트)"),
            ExportSettings::for_format(Format::Bmp),
        ),
        p(
            tn!("JPEG 시퀀스"),
            sequence,
            t!("번호 매긴 JPEG 스틸 (품질 90)"),
            ExportSettings::for_format(Format::Jpeg),
        ),
        p(
            tn!("Targa 시퀀스"),
            sequence,
            t!("번호 매긴 Targa 스틸 (24비트, 무압축)"),
            ExportSettings::for_format(Format::Targa),
        ),
        p(
            tn!("DPX 시퀀스"),
            sequence,
            t!("번호 매긴 DPX 스틸 (10비트 RGB)"),
            ExportSettings::for_format(Format::Dpx),
        ),
        p(
            tn!("OpenEXR 시퀀스"),
            sequence,
            t!("번호 매긴 OpenEXR 스틸 (half float, 선형, 무압축)"),
            ExportSettings::for_format(Format::OpenExr),
        ),
        p(
            tn!("애니메이션 GIF 640×360"),
            gif,
            t!("반복 GIF, 640×360, 15 fps"),
            ExportSettings {
                frame_size: Some((640, 360)),
                frame_rate: FrameRate::new(15, 1),
                ..ExportSettings::for_format(Format::Gif)
            },
        ),
        p(
            tn!("파형 오디오 48 kHz 16비트"),
            audio_only,
            t!("WAV, 스테레오 48 kHz 16비트 PCM"),
            audio(Format::Wav, SampleSize::Int16),
        ),
        p(
            tn!("파형 오디오 48 kHz 24비트"),
            audio_only,
            t!("WAV, 스테레오 48 kHz 24비트 PCM"),
            audio(Format::Wav, SampleSize::Int24),
        ),
        p(
            tn!("AIFF 48 kHz 16비트"),
            audio_only,
            t!("AIFF, 스테레오 48 kHz 16비트 PCM"),
            audio(Format::Aiff, SampleSize::Int16),
        ),
        p(
            tn!("AAC 오디오 48 kHz 320 kbps"),
            audio_only,
            t!("MPEG-4 오디오(.m4a), 스테레오 48 kHz AAC-LC 320 kbps"),
            audio(Format::Aac, SampleSize::Int16),
        ),
        p(
            "MP3 48 kHz 320 kbps",
            audio_only,
            t!("MP3 오디오(.mp3), 스테레오 48 kHz 320 kbps"),
            audio(Format::Mp3, SampleSize::Int16),
        ),
        p(
            tn!("FLAC 48 kHz 24비트"),
            audio_only,
            t!("FLAC, 스테레오 48 kHz 24비트, 무손실"),
            audio(Format::Flac, SampleSize::Int24),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::AudioCodec;

    #[test]
    fn presets_are_unique_and_start_with_the_default() {
        let all = presets();
        assert_eq!(all[0].name, DEFAULT_PRESET);
        assert_eq!(all[0].settings, ExportSettings::default());
        let mut names: Vec<String> = all.iter().map(|p| preset_key(p.name)).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), all.len());
        assert!(all.iter().all(|p| !p.description.is_empty()));
        // 분류마다 한 덩어리로 이어진다.
        let mut seen: Vec<&str> = Vec::new();
        for preset in &all {
            if seen.last() != Some(&preset.category) {
                assert!(!seen.contains(&preset.category), "{}", preset.category);
                seen.push(preset.category);
            }
        }
    }

    #[test]
    fn presets_set_what_filmcraft_sets() {
        let find = |name: &str| presets().into_iter().find(|p| p.name == name).unwrap().settings;
        let alpha = find("Apple ProRes 4444(알파 포함)");
        assert!(alpha.keeps_alpha());
        assert_eq!(
            (alpha.audio_codec(), alpha.sample_size(), alpha.sample_rate),
            (AudioCodec::Pcm, SampleSize::Int24, Some(48_000))
        );
        let intra = find("H.264 High 10 Intra");
        assert_eq!((intra.profile, intra.all_intra, intra.crf), (Profile::High10, true, 12));
        let gif = find("애니메이션 GIF 640×360");
        assert_eq!(
            (gif.frame_size, gif.frame_rate),
            (Some((640, 360)), FrameRate::new(15, 1))
        );
        assert_eq!(find("FLAC 48 kHz 24비트").sample_size(), SampleSize::Int24);
        assert_eq!(find("AAC 오디오 48 kHz 320 kbps").audio_bitrate_kbps, 320);
        let mp3 = find("MP3 48 kHz 320 kbps");
        assert_eq!(
            (mp3.format, mp3.audio_codec(), mp3.audio_bitrate_kbps, mp3.sample_rate),
            (Format::Mp3, AudioCodec::Mp3, 320, Some(48_000))
        );
        let vimeo = find("Vimeo 2160p 4K Ultra HD");
        assert_eq!(
            (vimeo.frame_size, vimeo.bitrate, vimeo.target_mbps, vimeo.max_mbps),
            (Some((3840, 2160)), BitrateMode::Vbr2, Some(50.0), Some(65.0))
        );
        assert_eq!(find("소셜 세로 1080×1920").scaling, Scaling::Fill);
        assert_eq!(find("소스와 일치 – 적응형 낮은 비트 전송률").adaptive_bits, 0.05);
    }

    #[test]
    fn names_compare_without_case_and_punctuation() {
        assert_eq!(preset_key("Vimeo 1080p Full-HD"), preset_key("vimeo 1080p full hd"));
        assert_eq!(
            find_preset("소스와 일치 - 적응형 중간 비트 전송률").map(|p| p.name),
            Some("소스와 일치 – 적응형 중간 비트 전송률")
        );
        assert!(find_preset("없는 사전 설정").is_none());
    }
}
