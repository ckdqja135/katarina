//! 클립 효과의 정의(이름·폴더·매개변수)와 효과별 규칙(울트라 키의 설정, 화면을 덮는지).

use std::path::PathBuf;

use katarina_core::{
    AudioStreamInfo, ClipId, EditCommand, Form, Fx, FxKind, MediaInfo, MediaKind, Project, VideoStreamInfo, ultra_key,
};

/// 1280×720 영상 하나를 V1·A1에 놓은 프로젝트와 V1의 클립.
fn loaded() -> (Project, ClipId) {
    let mut p = Project::new();
    p.load_media(MediaInfo {
        path: PathBuf::from("/videos/screen.mp4"),
        kind: MediaKind::Movie,
        frame_rate: katarina_core::FrameRate::new(30, 1).unwrap(),
        frame_count: 300,
        video: Some(VideoStreamInfo {
            hdr: None,
            interlaced: false,
            pixel_aspect: None,
            index: 0,
            codec: "h264".into(),
            width: 1280,
            height: 720,
            pix_fmt: "yuv420p".into(),
            color_space: None,
        }),
        audio: Some(AudioStreamInfo {
            index: 1,
            codec: "aac".into(),
            sample_rate: 48_000,
            channels: 2,
        }),
        notices: Vec::new(),
    });
    let clip = p.sequence().unwrap().video_tracks()[0].clips()[0].id;
    (p, clip)
}

fn values_of(p: &Project, clip: ClipId) -> Vec<i32> {
    let fx = &p.sequence().unwrap().clip(clip).unwrap().1.fx[0];
    (0..fx.kind.params().len()).map(|i| fx.value(i)).collect()
}

fn set(p: &mut Project, clip: ClipId, values: Vec<i32>) {
    p.apply(EditCommand::SetFx {
        clip,
        index: 0,
        values,
        reset: false,
        at: katarina_core::SeqFrame(0),
    })
    .unwrap();
}

#[test]
fn every_effect_has_a_name_a_folder_and_defaults_in_range() {
    let mut seen = std::collections::HashSet::new();
    for (i, kind) in FxKind::ALL.iter().enumerate() {
        assert!(seen.insert(*kind), "{kind:?} twice");
        // 비디오 효과가 먼저, 오디오 효과는 증폭부터.
        assert_eq!(
            kind.is_audio(),
            i >= FxKind::ALL.iter().position(|k| *k == FxKind::Amplify).unwrap()
        );
        assert!(!kind.name().is_empty() && !kind.english().is_empty());
        let (top, _, _) = kind.folder();
        assert!(["비디오 효과", "오디오 효과", "레거시"].contains(&top), "{kind:?}");
        let mut names = std::collections::HashSet::new();
        for param in kind.params() {
            // 색 보정은 묶음마다 같은 이름(채도, 색조…)이 있다(FilmCraft의 루메트리와 같다).
            assert!(
                names.insert(param.name) || *kind == FxKind::ColorGrading,
                "{kind:?}: {} twice",
                param.name
            );
            assert_eq!(param.clamp(param.default), param.default, "{kind:?}: {}", param.name);
            if let Form::Number { min, max, soft, .. } = param.form {
                assert!(
                    min <= soft.0 && soft.0 < soft.1 && soft.1 <= max,
                    "{kind:?}: {}",
                    param.name
                );
            }
        }
    }
    // 이번에 더한 효과들의 자리.
    assert_eq!(FxKind::UltraKey.folder(), ("비디오 효과", "키잉", "Keying"));
    assert_eq!(FxKind::Mirror.folder(), ("비디오 효과", "왜곡", "Distort"));
    assert_eq!(FxKind::ProcAmp.folder(), ("비디오 효과", "조정", "Adjust"));
    assert_eq!(FxKind::StudioReverb.folder(), ("오디오 효과", "잔향", "6"));
    assert_eq!(FxKind::DeEsser.folder(), ("오디오 효과", "진폭 및 압축", "1"));
    assert_eq!(FxKind::ParametricEq.params().len(), 35);
    assert_eq!(FxKind::ParametricEq.params()[17].name, "밴드 3 주파수");
    assert_eq!(Fx::new(FxKind::ParametricEq).value(17), 1000);
    // 오디오 효과 둘째 묶음과 색·이미지 컨트롤 효과.
    assert_eq!(FxKind::Dynamics.folder(), ("오디오 효과", "진폭 및 압축", "1"));
    assert_eq!(FxKind::FftFilter.folder(), ("오디오 효과", "필터 및 EQ", "3"));
    assert_eq!(FxKind::ChorusFlanger.folder(), ("오디오 효과", "변조", "4"));
    assert_eq!(FxKind::EnhanceSpeech.folder(), ("오디오 효과", "노이즈 감소/복원", "5"));
    assert_eq!(FxKind::SurroundReverb.folder(), ("오디오 효과", "잔향", "6"));
    assert_eq!(FxKind::Distortion.folder(), ("오디오 효과", "특수", "7"));
    assert_eq!(FxKind::Volume.folder(), ("오디오 효과", "", "z"));
    assert_eq!(FxKind::Extract.name(), "추출");
    assert_eq!(FxKind::CineonConverter.folder(), ("비디오 효과", "유틸리티", "Utility"));
    assert_eq!(FxKind::Emboss.folder(), ("비디오 효과", "사용 안 함", "Obsolete"));
    assert_eq!(FxKind::NoiseLegacy.folder(), ("레거시", "비디오 효과", "Video Effects"));
    // 파라미터 수(FilmCraft와 같다): 노치 6 × 3 + 폭, 그래픽 EQ 밴드 + 마스터, FFT 점 8 × 2 + 보간, 다이내믹 20,
    // 멀티밴드 36.
    for (kind, count) in [
        (FxKind::NotchFilter, 19),
        (FxKind::GraphicEq20, 21),
        (FxKind::GraphicEq30, 31),
        (FxKind::FftFilter, 17),
        (FxKind::Dynamics, 20),
        (FxKind::MultibandCompressor, 36),
        (FxKind::SurroundReverb, 11),
        (FxKind::ThreeWayColorCorrector, 14),
        (FxKind::ChannelMix, 13),
    ] {
        assert_eq!(kind.params().len(), count, "{kind:?}");
    }
    assert_eq!(FxKind::GraphicEq30.params()[29].name, "20 kHz");
    assert_eq!(Fx::new(FxKind::NotchFilter).value(13), 300, "notch 5 at 300 Hz");
    // 레거시는 같은 효과의 매개변수에서 몇 개가 없다.
    assert_eq!(FxKind::DirectionalBlurLegacy.params(), FxKind::DirectionalBlur.params());
    assert_eq!(FxKind::GaussianBlurLegacy.params(), &FxKind::GaussianBlur.params()[..2]);
    assert_eq!(FxKind::MosaicLegacy.params(), &FxKind::Mosaic.params()[..3]);
    assert_eq!(FxKind::NoiseLegacy.params(), &FxKind::Noise.params()[..3]);
}

#[test]
fn ultra_key_settings_write_their_values_like_filmcraft() {
    let (mut p, clip) = loaded();
    p.apply(EditCommand::ApplyFx {
        clips: vec![clip],
        kind: FxKind::UltraKey,
    })
    .unwrap();
    let first = ultra_key::PRESET_FIRST;
    // 처음에는 기본값 설정의 값이다.
    assert_eq!(values_of(&p, clip)[first..first + 13], ultra_key::preset(0).unwrap());

    // 강하게를 고르면 그 값들을 쓴다.
    let mut values = values_of(&p, clip);
    values[ultra_key::SETTING] = 2;
    set(&mut p, clip, values);
    let now = values_of(&p, clip);
    assert_eq!(now[first..first + 13], ultra_key::preset(2).unwrap());
    assert_eq!(now[first + 5], 100, "choke 10");

    // 설정을 그대로 두고 값 하나를 바꾸면 그 값만 저장된다(그리기는 설정의 값을 쓴다).
    let mut values = now.clone();
    values[first] = 123;
    set(&mut p, clip, values);
    assert_eq!(values_of(&p, clip)[first], 123);
    assert_eq!(values_of(&p, clip)[ultra_key::SETTING], 2);

    // 사용자 정의는 지금 값을 그대로 둔다. 되돌리면 앞의 값이다.
    let mut values = values_of(&p, clip);
    values[ultra_key::SETTING] = 3;
    set(&mut p, clip, values);
    assert_eq!(values_of(&p, clip)[first], 123);
    p.undo();
    assert_eq!(values_of(&p, clip)[ultra_key::SETTING], 2);
    // 느슨함을 고르면 바꾼 값도 설정의 값으로 돌아간다.
    let mut values = values_of(&p, clip);
    values[ultra_key::SETTING] = 1;
    set(&mut p, clip, values);
    assert_eq!(values_of(&p, clip)[first..first + 13], ultra_key::preset(1).unwrap());
}

#[test]
fn new_effects_know_when_they_keep_the_screen_covered() {
    let with = |kind: FxKind, changes: &[(usize, i32)]| {
        let mut fx = Fx::new(kind);
        for (i, v) in changes {
            fx.values[*i] = *v;
        }
        fx.keeps_cover()
    };
    // 울트라 키·색상 키는 합성일 때 투명한 곳을 만든다.
    assert!(!with(FxKind::UltraKey, &[]) && with(FxKind::UltraKey, &[(1, 1)]));
    assert!(!with(FxKind::ColorKey, &[]));
    // 둥근 자르기는 기본값(둥글기 40)에서도 모서리가 투명하다.
    assert!(!with(FxKind::RoundedCrop, &[]) && with(FxKind::RoundedCrop, &[(4, 0)]));
    // 변형: 그대로거나 키우기만 하면 덮는다. 줄이기·옮기기·돌리기·불투명도는 아니다.
    assert!(with(FxKind::Transform, &[]));
    assert!(with(FxKind::Transform, &[(5, 2000), (2, 6000)]), "200 % moved by 10 %");
    assert!(!with(FxKind::Transform, &[(5, 900)]));
    assert!(!with(FxKind::Transform, &[(2, 5100)]));
    assert!(!with(FxKind::Transform, &[(9, 50)]) && with(FxKind::Transform, &[(9, 3600)]));
    assert!(!with(FxKind::Transform, &[(10, 999)]));
    // 균일 비율을 끄면 비율 너비가 가로, 비율 높이가 세로다.
    assert!(!with(FxKind::Transform, &[(4, 0), (6, 900)]));
    assert!(!with(FxKind::Transform, &[(4, 0), (5, 900)]));
    assert!(with(FxKind::Transform, &[(4, 0), (6, 1200)]));
    // 미러: 축에 나란하고 반사가 그림 안을 읽을 때만.
    assert!(with(FxKind::Mirror, &[]) && with(FxKind::Mirror, &[(0, 6000)]) && !with(FxKind::Mirror, &[(0, 4000)]));
    assert!(with(FxKind::Mirror, &[(0, 4000), (2, 1800)]) && with(FxKind::Mirror, &[(1, 5000), (2, -900)]));
    assert!(!with(FxKind::Mirror, &[(2, 450)]));
    // 가우시안 흐림(레거시)은 가장자리를 반복하지 않아 흐리면 가장자리가 투명하다.
    assert!(with(FxKind::GaussianBlurLegacy, &[]) && !with(FxKind::GaussianBlurLegacy, &[(0, 100)]));
    // 채널 흐림은 알파를 흐리고 가장자리를 반복하지 않을 때만.
    assert!(with(FxKind::ChannelBlur, &[(0, 500)]) && !with(FxKind::ChannelBlur, &[(3, 500)]));
    assert!(with(FxKind::ChannelBlur, &[(3, 500), (4, 1)]));
    // 알파 조정: 반전하거나 줄이면 투명한 곳이 생기고, 마스크만이면 불투명하다.
    assert!(with(FxKind::AlphaAdjust, &[(1, 1)]) && !with(FxKind::AlphaAdjust, &[(0, 999)]));
    assert!(!with(FxKind::AlphaAdjust, &[(2, 1)]) && with(FxKind::AlphaAdjust, &[(2, 1), (3, 1)]));
    assert!(!with(FxKind::LogoCutout, &[]));
    for kind in [
        FxKind::Extract,
        FxKind::ColorPass,
        FxKind::FindEdges,
        FxKind::Median,
        FxKind::Emboss,
    ] {
        assert!(with(kind, &[(0, 1)]), "{kind:?}");
    }
}
