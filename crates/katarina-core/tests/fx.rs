//! 클립 효과의 정의(이름·폴더·매개변수)와 효과별 규칙(울트라 키의 설정, 화면을 덮는지).

use std::path::PathBuf;

use katarina_core::{
    AudioStreamInfo, ClipId, EditCommand, EditError, Extra, Form, Fx, FxKind, MediaInfo, MediaKind, Project,
    TEXT_MAX_BYTES, VideoStreamInfo, ultra_key,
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
        timecode: None,
        synthetic: None,
        identity: None,
        image_sequence: None,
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
    // 에코: 지금 장이 온전히 남으면(시작 강도 1) 덮는다. 최소는 감쇠도 1 이상, 혼합은 무게가 있으면 늘 덮는다.
    assert!(with(FxKind::Echo, &[]) && !with(FxKind::Echo, &[(2, 50)]) && with(FxKind::Echo, &[(2, 50), (1, 0)]));
    assert!(with(FxKind::Echo, &[(4, 2)]) && !with(FxKind::Echo, &[(4, 2), (3, 50)]));
    assert!(with(FxKind::Echo, &[(4, 6), (2, 50)]) && !with(FxKind::Echo, &[(4, 6), (2, 0)]));
    // 워프 안정기는 가장자리 합성만, 자동 리프레임은 시퀀스에 맞출 때만(클립을 화면에 채운다) 덮는다. 자동 정렬은
    // 가운데로 맞추거나 여백이 0이면 덮는 그림을 옮기지 않는다.
    assert!(!with(FxKind::WarpStabilizer, &[]) && with(FxKind::WarpStabilizer, &[(4, 3)]));
    assert!(with(FxKind::AutoReframe, &[]) && !with(FxKind::AutoReframe, &[(4, 1)]));
    assert!(with(FxKind::AutoAlign, &[]) && with(FxKind::AutoAlign, &[(0, 1), (1, 3)]));
    assert!(!with(FxKind::AutoAlign, &[(0, 1), (2, 10)]) && !with(FxKind::AutoAlign, &[(1, 3), (3, 10)]));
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

#[test]
fn point_geometry_and_generators_follow_filmcraft() {
    // 자리(FilmCraft의 폴더), 한국어 이름, 매개변수 수.
    for (kind, folder, name, count) in [
        (FxKind::CornerPin, "왜곡", "모서리 고정", 8),
        (FxKind::Magnify, "왜곡", "돋보기", 8),
        (FxKind::Twirl, "왜곡", "소용돌이", 4),
        (FxKind::Spherize, "왜곡", "구형화", 3),
        (FxKind::Offset, "변형", "오프셋", 3),
        (FxKind::Rotate3d, "변형", "3D 회전", 6),
        (FxKind::Spacer, "변형", "스페이서", 8),
        (FxKind::Basic3d, "원근", "기본 3D", 3),
        (FxKind::Gradient, "생성", "그레이디언트", 10),
        (FxKind::FourColorGradient, "생성", "4색 그라디언트", 14),
        (FxKind::FocusBlur, "흐림 및 선명", "초점 흐림", 8),
        (FxKind::Clone, "유틸리티", "복제", 4),
        (FxKind::Stroke, "유틸리티", "선", 5),
    ] {
        assert_eq!(kind.folder().0, "비디오 효과", "{kind:?}");
        assert_eq!(kind.folder().1, folder, "{kind:?}");
        assert_eq!(kind.name(), name);
        assert_eq!(kind.params().len(), count, "{kind:?}");
    }
    assert_eq!(FxKind::Gradient.folder().2, "Generate");
    for kind in [FxKind::MagnifyLegacy, FxKind::TwirlLegacy, FxKind::Ramp] {
        assert_eq!(kind.folder(), ("레거시", "비디오 효과", "Video Effects"), "{kind:?}");
    }
    // 레거시 돋보기·소용돌이는 같은 매개변수다.
    assert_eq!(FxKind::MagnifyLegacy.params(), FxKind::Magnify.params());
    assert_eq!(FxKind::TwirlLegacy.params(), FxKind::Twirl.params());
    // 점은 원본의 %(소수 두 자리)이고 기본값은 FilmCraft의 자동 위치다: 모서리 고정은 화면의 네 모서리, 4색
    // 그라디언트는 모서리에서 ¼ 안쪽, 그레이디언트는 위·아래 가운데, 램프 끝은 화면 가운데.
    let real = |kind: FxKind| {
        let fx = Fx::new(kind);
        (0..kind.params().len()).map(|i| fx.real(i)).collect::<Vec<_>>()
    };
    assert_eq!(
        real(FxKind::CornerPin),
        [0.0, 0.0, 100.0, 0.0, 0.0, 100.0, 100.0, 100.0]
    );
    assert_eq!(real(FxKind::FourColorGradient)[..2], [25.0, 25.0]);
    assert_eq!(real(FxKind::FourColorGradient)[9..11], [75.0, 75.0]);
    assert_eq!(real(FxKind::Gradient)[..2], [50.0, 0.0]);
    assert_eq!(real(FxKind::Gradient)[3..5], [50.0, 100.0]);
    assert_eq!(real(FxKind::Ramp)[3..5], [50.0, 50.0]);
    assert_eq!(FxKind::CornerPin.params()[0].name, "왼쪽 위 X");
    // 각도와 크기: 소용돌이 50°·30, 돋보기 200 %·100, 선 너비 4, 스페이서 여백 40, 초점 흐림 크기·페더 200, 흐림 양 20.
    assert_eq!(real(FxKind::Twirl)[..2], [50.0, 30.0]);
    assert_eq!(real(FxKind::Magnify)[3..5], [200.0, 100.0]);
    assert_eq!(real(FxKind::Stroke)[1], 4.0);
    assert_eq!(real(FxKind::Spacer)[..4], [40.0; 4]);
    assert_eq!(real(FxKind::FocusBlur)[4..7], [200.0, 200.0, 20.0]);
    assert_eq!(real(FxKind::Rotate3d)[3], 50.0);
    assert_eq!(Fx::new(FxKind::FourColorGradient).value(5), 0x00_FF00);
}

#[test]
fn animated_presets_and_short_form_looks_follow_filmcraft() {
    // 자리(FilmCraft의 폴더), 한국어 이름, 매개변수 수.
    for (kind, folder, english, name, count) in [
        (FxKind::CameraShake, "변형", "Transform", "카메라 흔들림", 7),
        (FxKind::Wiggle, "변형", "Transform", "흔들기", 6),
        (FxKind::Grow, "변형", "Transform", "확대", 5),
        (FxKind::Shrink, "변형", "Transform", "축소", 5),
        (FxKind::Move, "변형", "Transform", "이동", 6),
        (FxKind::Spin, "변형", "Transform", "회전", 5),
        (FxKind::WaveWarp, "왜곡", "Distort", "파동 왜곡", 4),
        (FxKind::StrobeLight, "스타일화", "Stylize", "스트로브 조명", 4),
        (FxKind::PosterizeTime, "시간", "Time", "시간 포스터화", 1),
        (FxKind::RgbSplit, "조명 및 글로우", "Lights & Glows", "RGB 분할", 6),
    ] {
        assert_eq!(kind.folder(), ("비디오 효과", folder, english), "{kind:?}");
        assert_eq!(kind.name(), name);
        assert_eq!(kind.params().len(), count, "{kind:?}");
        assert!(!kind.is_audio());
    }
    // 기본값(실제 값): FilmCraft의 기본값과 같다.
    let real = |kind: FxKind| {
        let fx = Fx::new(kind);
        (0..kind.params().len()).map(|i| fx.real(i)).collect::<Vec<_>>()
    };
    assert_eq!(real(FxKind::CameraShake), [20.0, 1.0, 5.0, 4.0, 3.0, 0.0, 0.0]);
    assert_eq!(real(FxKind::Wiggle), [2.0, 20.0, 0.0, 0.0, 0.0, 0.0]);
    assert_eq!(real(FxKind::Grow), [100.0, 120.0, 50.0, 50.0, 0.0]);
    assert_eq!(real(FxKind::Shrink), [120.0, 100.0, 50.0, 50.0, 0.0]);
    assert_eq!(real(FxKind::Move), [-100.0, 0.0, 0.0, 0.0, 3.0, 0.0]);
    assert_eq!(real(FxKind::Spin), [360.0, 50.0, 50.0, 3.0, 100.0]);
    assert_eq!(real(FxKind::WaveWarp), [10.0, 40.0, 90.0, 1.0]);
    assert_eq!(real(FxKind::StrobeLight)[1..], [0.0, 0.05, 0.5]);
    assert_eq!(Fx::new(FxKind::StrobeLight).value(0), 0xFF_FFFF);
    assert_eq!(real(FxKind::PosterizeTime), [12.0]);
    assert_eq!(real(FxKind::RgbSplit), [0.0, 10.0, 0.0, 50.0, 50.0, 0.0]);
    assert_eq!(
        FxKind::Grow.params()[4].form,
        Form::Choice(&["선형", "천천히 들어가기", "천천히 나오기", "천천히 시작 및 끝"])
    );
    assert_eq!(FxKind::Wiggle.params()[4].name, "크기");
    assert_eq!(FxKind::Move.params()[0].name, "오프셋 시작 X");

    let with = |kind: FxKind, changes: &[(usize, i32)]| {
        let mut fx = Fx::new(kind);
        for (i, v) in changes {
            fx.values[*i] = *v;
        }
        fx.keeps_cover()
    };
    // 흔들면 가장자리가 드러난다. 키우기만 하면(중앙이 화면 안) 덮고, 줄이거나 옮기거나 돌리면 아니다.
    assert!(!with(FxKind::CameraShake, &[]) && with(FxKind::CameraShake, &[(0, 0), (1, 0), (2, 0)]));
    assert!(!with(FxKind::Wiggle, &[]) && with(FxKind::Wiggle, &[(1, 0)]));
    assert!(with(FxKind::Grow, &[]) && with(FxKind::Shrink, &[]));
    assert!(!with(FxKind::Grow, &[(0, 900)]) && !with(FxKind::Grow, &[(2, -100)]));
    assert!(!with(FxKind::Move, &[]) && with(FxKind::Move, &[(0, 0)]));
    assert!(!with(FxKind::Spin, &[]) && with(FxKind::Spin, &[(0, 0), (4, 1500)]));
    assert!(!with(FxKind::Spin, &[(0, 0), (4, 900)]));
    assert!(!with(FxKind::WaveWarp, &[]) && with(FxKind::WaveWarp, &[(0, 0)]));
    for kind in [FxKind::StrobeLight, FxKind::PosterizeTime, FxKind::RgbSplit] {
        assert!(with(kind, &[]), "{kind:?}");
    }
}

#[test]
fn clip_time_effects_give_each_clip_its_own_clock() {
    // 같은 원본에서 이어지는 두 클립(0–99, 100–299).
    let two = |kind: FxKind| {
        let (mut p, _) = loaded();
        p.apply(EditCommand::AddEdit {
            at: katarina_core::SeqFrame(100),
        })
        .unwrap();
        let clips: Vec<ClipId> = p.sequence().unwrap().video_tracks()[0]
            .clips()
            .iter()
            .map(|c| c.id)
            .collect();
        p.apply(EditCommand::ApplyFx { clips, kind }).unwrap();
        p.render_plan().unwrap()
    };
    // 시간과 상관없는 효과는 한 목록이고 구간이 합쳐진다(전과 같다).
    let plan = two(FxKind::Invert);
    assert_eq!((plan.looks.len(), plan.segments.len()), (1, 1));
    assert_eq!(plan.clocks, [None]);
    // 클립 시간으로 움직이는 효과는 클립마다 그 시계(원본 시작, 길이)와 함께 따로 담긴다.
    let plan = two(FxKind::Grow);
    assert_eq!((plan.looks.len(), plan.segments.len()), (2, 2));
    let clocks: Vec<(i64, i64)> = plan
        .clocks
        .iter()
        .map(|c| {
            let c = c.unwrap();
            (c.source_in.0, c.frames)
        })
        .collect();
    let rate = katarina_core::FrameRate::new(30, 1).unwrap();
    assert_eq!(clocks, [(0, 100), (rate.frame_to_tick(100).0, 200)]);
    assert_ne!(plan.segments[0].fx, plan.segments[1].fx);
}

#[test]
fn text_parameters_keep_their_text_and_forget_the_default() {
    let (mut p, clip) = loaded();
    p.apply(EditCommand::ApplyFx {
        clips: vec![clip],
        kind: FxKind::SimpleText,
    })
    .unwrap();
    let fx = |p: &Project| p.sequence().unwrap().clip(clip).unwrap().1.fx[0].clone();
    assert_eq!(fx(&p).text(0), "Simple Text");
    let set = |p: &mut Project, param: usize, extra: Extra| {
        p.apply(EditCommand::SetFxExtra {
            clip,
            index: 0,
            param,
            extra: Some(extra),
        })
    };
    set(&mut p, 0, Extra::Text("자막 글자".into())).unwrap();
    assert_eq!(fx(&p).text(0), "자막 글자");
    // 처음 글자로 되돌리면 값을 지운다.
    set(&mut p, 0, Extra::Text("Simple Text".into())).unwrap();
    assert!(fx(&p).extras.is_empty() && fx(&p).is_default());
    // 너무 긴 글자, 글자가 아닌 매개변수, 글자 매개변수의 다른 값은 받지 않는다.
    assert_eq!(
        set(&mut p, 0, Extra::Text("가".repeat(TEXT_MAX_BYTES / 3 + 1))),
        Err(EditError::NoEffect)
    );
    assert_eq!(set(&mut p, 3, Extra::Text("64".into())), Err(EditError::NoEffect));
    assert_eq!(set(&mut p, 0, Extra::Point(1, 1)), Err(EditError::NoEffect));
    // 번인의 접두사는 처음에 비어 있다.
    assert_eq!(Fx::new(FxKind::MetadataBurnIn).text(8), "");
}

#[test]
fn clip_info_effects_give_each_clip_its_names_and_place() {
    // 같은 원본에서 이어지는 두 클립(0–99, 100–299). 두 번째는 이름을 바꾼다.
    let (mut p, _) = loaded();
    p.apply(EditCommand::AddEdit {
        at: katarina_core::SeqFrame(100),
    })
    .unwrap();
    let clips: Vec<ClipId> = p.sequence().unwrap().video_tracks()[0]
        .clips()
        .iter()
        .map(|c| c.id)
        .collect();
    p.apply(EditCommand::RenameClips {
        clips: vec![clips[1]],
        name: "인터뷰".into(),
    })
    .unwrap();
    p.apply(EditCommand::ApplyFx {
        clips: clips.clone(),
        kind: FxKind::ClipName,
    })
    .unwrap();
    let plan = p.render_plan().unwrap();
    assert_eq!((plan.looks.len(), plan.segments.len()), (2, 2));
    let stamps: Vec<(String, String, i64)> = plan
        .stamps
        .iter()
        .map(|s| {
            let s = s.as_ref().unwrap();
            (s.clip_name.clone(), s.file_name.clone(), s.clip.start.0)
        })
        .collect();
    assert_eq!(
        stamps,
        [
            ("screen.mp4".into(), "screen.mp4".into(), 0),
            ("인터뷰".into(), "screen.mp4".into(), 100)
        ]
    );
    assert!(plan.clocks.iter().all(Option::is_some));
    let name = &p.sequence().unwrap().name;
    assert!(plan.stamps.iter().all(|s| s.as_ref().unwrap().sequence_name == *name));
    // 글자를 정해 그리는 단순 텍스트는 클립의 정보가 없고 두 클립이 한 목록이다.
    let (mut p, clip) = loaded();
    p.apply(EditCommand::ApplyFx {
        clips: vec![clip],
        kind: FxKind::SimpleText,
    })
    .unwrap();
    let plan = p.render_plan().unwrap();
    assert_eq!(
        (plan.stamps.len(), plan.stamps[0].is_none(), plan.clocks[0]),
        (1, true, None)
    );
}

#[test]
fn analysing_effects_know_their_clip_and_read_its_own_frames() {
    // 분석하는 효과는 클립의 정보(그 클립)와 시계를 받는다. 클립 자신의 장들은 모션·효과 없이 처음부터 끝까지다.
    let (mut p, clip) = loaded();
    p.apply(EditCommand::Trim {
        clip,
        edge: katarina_core::Edge::In,
        delta: 40,
        ripple: true,
        linked: true,
    })
    .unwrap();
    let clip = p.sequence().unwrap().video_tracks()[0].clips()[0].clone();
    for kind in [FxKind::WarpStabilizer, FxKind::AutoReframe, FxKind::AutoAlign] {
        let (mut p, id) = (p.clone(), clip.id);
        p.apply(EditCommand::ApplyFx { clips: vec![id], kind }).unwrap();
        let plan = p.render_plan().unwrap();
        assert_eq!(plan.stamps[0].as_ref().unwrap().clip.id, id, "{kind:?}");
        assert!(plan.clocks[0].is_some(), "{kind:?}");
    }
    let rate = p.render_plan().unwrap().output.frame_rate;
    let frames = katarina_core::clip_frames(&clip, rate);
    assert_eq!(frames.len(), 1);
    let f = &frames[0];
    assert_eq!(
        (f.seq_start.0, f.src_out.0 - f.src_in.0, f.fx, f.timing),
        (0, clip.frames, None, None)
    );
    assert_eq!(f.effects, katarina_core::Effects::default());
    assert_eq!(f.src_in.0, 40);
    assert_eq!(f.src_in, p.render_plan().unwrap().segments[0].src_in);
}

#[test]
fn point_geometry_knows_when_it_keeps_the_screen_covered() {
    let with = |kind: FxKind, changes: &[(usize, i32)]| {
        let mut fx = Fx::new(kind);
        for (i, v) in changes {
            fx.values[*i] = *v;
        }
        fx.keeps_cover()
    };
    // 모서리 고정: 볼록하고 화면의 네 모서리를 품을 때만. 안으로 당기거나 엇갈리면(나비 모양) 아니다. 180° 뒤집은
    // 사각형은 볼록하고 화면을 덮는다.
    assert!(with(FxKind::CornerPin, &[]));
    assert!(with(FxKind::CornerPin, &[(0, -1000), (7, 11_000)]));
    assert!(!with(FxKind::CornerPin, &[(0, 1000)]));
    assert!(!with(FxKind::CornerPin, &[(0, 10_000), (2, 0)]));
    assert!(with(
        FxKind::CornerPin,
        &[(0, 12_000), (1, 12_000), (6, -2000), (7, -2000)]
    ));
    // 소용돌이: 원(반경은 짧은 변의 %)이 화면 안일 때만. 구형화: 중심이 화면 안일 때만.
    assert!(
        with(FxKind::Twirl, &[]) && !with(FxKind::Twirl, &[(2, 1000)]) && with(FxKind::Twirl, &[(0, 0), (2, 1000)])
    );
    assert!(with(FxKind::TwirlLegacy, &[(1, 500)]) && !with(FxKind::TwirlLegacy, &[(1, 600)]));
    assert!(with(FxKind::Spherize, &[(0, 500)]) && !with(FxKind::Spherize, &[(0, 500), (1, -100)]));
    // 돋보기·기본 3D·3D 회전은 그대로일 때만(그림 밖을 읽을 수 있다).
    assert!(!with(FxKind::Magnify, &[]) && with(FxKind::Magnify, &[(6, 0)]));
    assert!(with(FxKind::Basic3d, &[]) && !with(FxKind::Basic3d, &[(2, 10)]));
    assert!(with(FxKind::Rotate3d, &[(3, 100)]) && !with(FxKind::Rotate3d, &[(2, 10)]));
    // 스페이서는 배경을 채우거나 여백이 없을 때만, 복제는 간격 없이 정사각형으로 나눌 때만, 선은 선만이 아닐 때.
    assert!(!with(FxKind::Spacer, &[]) && with(FxKind::Spacer, &[(6, 1)]) && with(FxKind::Spacer, &[(0, 0)]));
    assert!(!with(FxKind::Spacer, &[(0, 0), (4, 0)]));
    assert!(!with(FxKind::Clone, &[]) && with(FxKind::Clone, &[(1, 2)]) && !with(FxKind::Clone, &[(1, 2), (2, 10)]));
    assert!(with(FxKind::Stroke, &[]) && !with(FxKind::Stroke, &[(4, 1)]));
    for kind in [
        FxKind::Offset,
        FxKind::Gradient,
        FxKind::FourColorGradient,
        FxKind::Ramp,
        FxKind::FocusBlur,
    ] {
        assert!(with(kind, &[]), "{kind:?}");
    }
}
