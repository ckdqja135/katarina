//! 내장 사전 설정: FilmCraft(`crates/export/src/presets.rs`)의 목록 가운데 이 FFmpeg로 만들 수 있는 형식의 것.
//! 이름과 분류는 FilmCraft의 한국어 번역이고 순서도 같다.

use katarina_core::FrameRate;

use crate::args::ExportSettings;
use crate::format::{BitrateMode, DnxhrProfile, Format, ProResProfile, Profile, SampleSize};

/// 처음 내보내기 화면의 사전 설정.
pub const DEFAULT_PRESET: &str = "소스와 일치 – 적응형 높은 비트 전송률";

/// 이름 붙은 설정 묶음.
#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub name: &'static str,
    /// 사전 설정 목록에서 묶이는 분류.
    pub category: &'static str,
    pub settings: ExportSettings,
}

/// 내장 사전 설정(목록 순서).
pub fn presets() -> Vec<Preset> {
    let p = |name, category, settings| Preset {
        name,
        category,
        settings,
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
    let (match_source, broadcast, sequence, gif, audio_only) =
        ("소스와 일치", "방송", "이미지 시퀀스", "애니메이션 GIF", "오디오만");
    vec![
        p(DEFAULT_PRESET, match_source, ExportSettings::default()),
        p("Apple ProRes 422 HQ", broadcast, prores(ProResProfile::Hq, false)),
        p("Apple ProRes 422", broadcast, prores(ProResProfile::Standard, false)),
        p("Apple ProRes 422 LT", broadcast, prores(ProResProfile::Lt, false)),
        p("Apple ProRes 422 Proxy", broadcast, prores(ProResProfile::Proxy, false)),
        p("Apple ProRes 4444", broadcast, prores(ProResProfile::P4444, false)),
        p(
            "Apple ProRes 4444(알파 포함)",
            broadcast,
            prores(ProResProfile::P4444, true),
        ),
        p("Apple ProRes 4444 XQ", broadcast, prores(ProResProfile::P4444Xq, false)),
        p("Avid DNxHR HQ", broadcast, dnxhr(DnxhrProfile::Hq)),
        p("Avid DNxHR SQ", broadcast, dnxhr(DnxhrProfile::Sq)),
        p("Avid DNxHR LB", broadcast, dnxhr(DnxhrProfile::Lb)),
        p("H.264 High 10 마스터", broadcast, high10(16, false)),
        p("H.264 High 10 Intra", broadcast, high10(12, true)),
        p("PNG 시퀀스", sequence, ExportSettings::for_format(Format::Png)),
        p("TIFF 시퀀스", sequence, ExportSettings::for_format(Format::Tiff)),
        p("BMP 시퀀스", sequence, ExportSettings::for_format(Format::Bmp)),
        p("JPEG 시퀀스", sequence, ExportSettings::for_format(Format::Jpeg)),
        p("Targa 시퀀스", sequence, ExportSettings::for_format(Format::Targa)),
        p("DPX 시퀀스", sequence, ExportSettings::for_format(Format::Dpx)),
        p("OpenEXR 시퀀스", sequence, ExportSettings::for_format(Format::OpenExr)),
        p(
            "애니메이션 GIF 640×360",
            gif,
            ExportSettings {
                frame_size: Some((640, 360)),
                frame_rate: FrameRate::new(15, 1),
                ..ExportSettings::for_format(Format::Gif)
            },
        ),
        p(
            "파형 오디오 48 kHz 16비트",
            audio_only,
            audio(Format::Wav, SampleSize::Int16),
        ),
        p(
            "파형 오디오 48 kHz 24비트",
            audio_only,
            audio(Format::Wav, SampleSize::Int24),
        ),
        p("AIFF 48 kHz 16비트", audio_only, audio(Format::Aiff, SampleSize::Int16)),
        p(
            "AAC 오디오 48 kHz 320 kbps",
            audio_only,
            audio(Format::Aac, SampleSize::Int16),
        ),
        p("FLAC 48 kHz 24비트", audio_only, audio(Format::Flac, SampleSize::Int24)),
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
        let mut names: Vec<&str> = all.iter().map(|p| p.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), all.len());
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
    }
}
