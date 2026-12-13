//! 효과 사전 설정: 저장, 적용과 키프레임 옮기기, 위치 비율, 마스크, 기본 사전 설정, 파일, 프리미어 `.prfpset`.

use std::path::PathBuf;

use katarina_core::effect_preset::{Fixed, builtin_presets, capture, prfpset, read_file, write_file};
use katarina_core::mask::{MaskEdit, MaskOwner, MaskPath};
use katarina_core::{
    AssetId, AudioStreamInfo, ClipId, EditCommand, EditError, EffectPreset, Effects, FrameRate, Fx, FxKind, Keyframe,
    KeyframeMode, MediaInfo, MediaKind, PlaceTrack, Project, Property, SdrConversion, SeqFrame, TICKS_PER_SECOND, Tick,
    TrackId, TrackKind, VideoStreamInfo,
};

fn fps30() -> FrameRate {
    FrameRate::new(30, 1).unwrap()
}

fn sec(s: f64) -> Tick {
    Tick((s * TICKS_PER_SECOND as f64).round() as i64)
}

/// 12초짜리 영상(소리 있음).
fn media(name: &str, sound: bool) -> MediaInfo {
    MediaInfo {
        path: PathBuf::from(format!("/videos/{name}.mp4")),
        kind: MediaKind::Movie,
        frame_rate: fps30(),
        frame_count: 360,
        video: Some(VideoStreamInfo {
            hdr: None,
            interlaced: false,
            pixel_aspect: None,
            index: 0,
            codec: "h264".into(),
            width: 1920,
            height: 1080,
            pix_fmt: "yuv420p".into(),
            color_space: None,
        }),
        audio: sound.then(|| AudioStreamInfo {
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
    }
}

/// 영상 하나를 V1·A1에 놓은 프로젝트.
fn loaded() -> Project {
    let mut p = Project::new();
    p.load_media(media("바다", true));
    p
}

fn track(p: &Project, name: &str) -> TrackId {
    p.sequence().unwrap().tracks().find(|t| t.name == name).unwrap().id
}

fn clip_on(p: &Project, name: &str) -> ClipId {
    p.sequence().unwrap().tracks().find(|t| t.name == name).unwrap().clips()[0].id
}

/// 소리 없는 영상을 V2의 `[0, frames)`에 놓는다.
fn place_on_v2(p: &mut Project, frames: i64) -> ClipId {
    p.apply(EditCommand::Import(media("산", false))).unwrap();
    let asset: AssetId = p.assets().last().unwrap().id;
    p.apply(EditCommand::Place {
        asset,
        source_in: Tick(0),
        frames,
        at: SeqFrame(0),
        video: Some(PlaceTrack::Track(track(p, "V2"))),
        audio: None,
        insert: false,
    })
    .unwrap();
    clip_on(p, "V2")
}

fn clip(p: &Project, id: ClipId) -> katarina_core::Clip {
    p.sequence().unwrap().clip(id).unwrap().1.clone()
}

fn apply(p: &mut Project, clips: Vec<ClipId>, preset: &EffectPreset) -> Result<(), EditError> {
    p.apply(EditCommand::ApplyPreset {
        clips,
        preset: Box::new(preset.clone()),
    })
}

fn times(keys: &[Keyframe]) -> Vec<Tick> {
    keys.iter().map(|k| k.at).collect()
}

#[test]
fn keyframes_are_placed_by_scale_or_anchored_to_the_in_or_out_point() {
    // 원본 100–120초를 쓰는 20초 클립에, 10초 클립에서 저장한 1초·9초의 키프레임.
    let span = (sec(100.0), sec(120.0));
    assert_eq!(KeyframeMode::Scale.place(sec(1.0), sec(10.0), span), sec(102.0));
    assert_eq!(KeyframeMode::AnchorIn.place(sec(1.0), sec(10.0), span), sec(101.0));
    assert_eq!(KeyframeMode::AnchorOut.place(sec(9.0), sec(10.0), span), sec(119.0));
    // 길이를 모르면 시작에서 잰다.
    assert_eq!(KeyframeMode::Scale.place(sec(1.0), Tick(0), span), sec(101.0));
}

#[test]
fn a_saved_preset_applies_its_values_and_keyframes_to_another_clip() {
    let mut p = loaded();
    let v1 = clip_on(&p, "V1");
    let v2 = place_on_v2(&mut p, 90);
    // V1(원본 2–14초를 쓴다고 하고): 비율 50 %, 불투명도 키프레임 3초·13초, 흐림 키프레임 13초.
    let mut source = clip(&p, v1);
    source.source_in = sec(2.0);
    source.effects.scale = 500;
    source.effects.volume = -60;
    *source.keyframes.of_mut(Property::Opacity) =
        vec![Keyframe::new(sec(3.0), (1000, 0)), Keyframe::new(sec(13.0), (0, 0))];
    let mut blur = Fx::new(FxKind::GaussianBlur);
    blur.keys.insert(0, vec![Keyframe::new(sec(13.0), (300, 0))]);
    source.fx = vec![Fx::new(FxKind::Mosaic), blur];
    let fixed = Fixed {
        motion: true,
        opacity: true,
        volume: true,
        ..Fixed::default()
    };
    let mut preset = capture(&source, TrackKind::Video, fixed, &[1], fps30(), (1920, 1080));
    // 영상 클립에서는 볼륨을 담지 않고, 키프레임은 시작 지점에서 잰다.
    assert!(preset.fixed.motion && preset.fixed.opacity && !preset.fixed.volume);
    assert_eq!(preset.length, sec(12.0));
    assert_eq!(times(preset.keyframes.of(Property::Opacity)), vec![sec(1.0), sec(11.0)]);
    assert_eq!(preset.fx.len(), 1);
    assert_eq!(times(&preset.fx[0].keys[&0]), vec![sec(11.0)]);
    assert_eq!(preset.effect_names(), vec!["모션", "불투명도", "가우시안 흐림"]);

    // 끝 지점에 고정: 3초 클립의 끝에서 같은 거리(11초 → 2초).
    preset.name = "흐려지며 작게".into();
    preset.mode = KeyframeMode::AnchorOut;
    apply(&mut p, vec![v2], &preset).unwrap();
    assert_eq!(p.history().last().unwrap().label, "프리셋 적용");
    let after = clip(&p, v2);
    assert_eq!(after.effects.scale, 500);
    assert_eq!(times(after.keyframes.of(Property::Opacity)), vec![sec(-8.0), sec(2.0)]);
    assert_eq!(after.fx.len(), 1);
    assert_eq!(times(&after.fx[0].keys[&0]), vec![sec(2.0)]);
    p.undo();
    assert_eq!(clip(&p, v2).fx.len(), 0);

    // 비율 조정: 12초가 3초로 줄어든다(1초 → 0.25초).
    preset.mode = KeyframeMode::Scale;
    apply(&mut p, vec![v2], &preset).unwrap();
    assert_eq!(
        times(clip(&p, v2).keyframes.of(Property::Opacity)),
        vec![sec(0.25), sec(2.75)]
    );
}

#[test]
fn video_and_audio_parts_go_to_linked_clips_of_their_kind() {
    let mut p = loaded();
    let (v1, a1) = (clip_on(&p, "V1"), clip_on(&p, "A1"));
    let mut quiet = EffectPreset::new("조용히");
    quiet.fixed.volume = true;
    quiet.effects.volume = -120;
    // 영상 클립만 고르면 연결된 소리 클립이 받는다.
    apply(&mut p, vec![v1], &quiet).unwrap();
    assert_eq!(clip(&p, a1).effects.volume, -120);
    assert_eq!(clip(&p, v1).effects, Effects::default());
    // 받을 클립이 없으면 거부한다.
    let v2 = place_on_v2(&mut p, 60);
    assert_eq!(apply(&mut p, vec![v2], &quiet), Err(EditError::NoClipForEffect));
}

#[test]
fn positions_follow_the_sequence_frame_and_masks_stay_without_preset_masks() {
    let mut p = loaded();
    p.apply(EditCommand::SequenceSettings {
        name: "세로".into(),
        width: 1080,
        height: 1920,
        sample_rate: 48_000,
        scale_motion: false,
        sdr: SdrConversion::default(),
    })
    .unwrap();
    let v1 = clip_on(&p, "V1");
    p.apply(EditCommand::Mask {
        clip: v1,
        owner: MaskOwner::Opacity,
        edit: MaskEdit::Create {
            path: MaskPath::ellipse((960.0, 540.0), (200.0, 200.0)),
        },
        at: SeqFrame(0),
    })
    .unwrap();
    let masks = clip(&p, v1).masks;
    assert_eq!(masks.len(), 1);
    let presets = builtin_presets();
    let find = |name: &str| presets.iter().find(|p| p.name == name).unwrap().clone();
    // 1920×1080에서 정한 오른쪽 위 자리는 세로 화면의 오른쪽 위다.
    apply(&mut p, vec![v1], &find("PiP 35% 오른쪽 위")).unwrap();
    let after = clip(&p, v1);
    assert_eq!(after.effects.scale, 350);
    assert_eq!(after.effects.position, Some((8640, 4213)));
    // 마스크가 없는 사전 설정은 클립의 마스크를 남긴다.
    apply(&mut p, vec![v1], &find("페이드 인")).unwrap();
    let after = clip(&p, v1);
    assert_eq!(after.masks, masks);
    let opacity = after.keyframes.of(Property::Opacity);
    assert_eq!(times(opacity), vec![sec(0.0), sec(1.0)]);
    assert_eq!((opacity[0].value.0, opacity[1].value.0), (0, 1000));
}

#[test]
fn builtin_presets_are_ten_named_animatable_video_presets() {
    let presets = builtin_presets();
    assert_eq!(presets.len(), 10);
    let mut paths: Vec<String> = presets.iter().map(EffectPreset::path).collect();
    paths.dedup();
    assert_eq!(paths.len(), 10);
    for preset in &presets {
        assert!(
            preset.builtin && !preset.description.is_empty() && preset.folder.len() == 1,
            "{}",
            preset.name
        );
        assert!(
            preset.applies_to(TrackKind::Video) && !preset.applies_to(TrackKind::Audio),
            "{}",
            preset.name
        );
        for fx in &preset.fx {
            assert!(fx.keys.keys().all(|i| fx.kind.animates(*i)), "{}", preset.name);
        }
    }
    // 흐림 아웃은 클립 끝 1초 동안이다.
    let out = presets.iter().find(|p| p.name == "흐림 아웃").unwrap();
    assert_eq!(out.mode, KeyframeMode::AnchorOut);
    assert_eq!(times(&out.fx[0].keys[&0]), vec![sec(9.0), sec(10.0)]);
}

#[test]
fn preset_files_round_trip_and_refuse_other_formats() {
    let mut presets = builtin_presets();
    presets[0].folder = vec!["내 것".into()];
    let text = write_file(&presets);
    let read = read_file(text.as_bytes()).unwrap();
    // 내장 표시는 파일에 남지 않는다.
    let unmarked: Vec<EffectPreset> = presets
        .iter()
        .cloned()
        .map(|mut p| {
            p.builtin = false;
            p
        })
        .collect();
    assert_eq!(read, unmarked);
    assert!(read_file(br#"{"format":"katarina.export-presets","version":1,"presets":[]}"#).is_err());
    assert!(read_file(br#"{"format":"katarina.effect-presets","version":99,"presets":[]}"#).is_err());
    assert!(read_file(b"not json").is_err());
    // 범위 밖의 값과 키프레임을 가질 수 없는 매개변수의 키프레임은 맞춘다.
    let wild = text.replacen("\"values\": [\n            0,", "\"values\": [\n            999999,", 1);
    let wild = read_file(wild.as_bytes()).unwrap();
    assert_eq!(wild[0].fx[0].values[0], 30_000);
}

const PACK: &str = r#"<?xml version="1.0" encoding="UTF-8" ?>
<PremiereData Version="3">
	<Tree ObjectID="1" Version="1">
		<RootBin ObjectRef="2"/>
	</Tree>
	<BinTreeItem ObjectID="2">
		<Items Version="1"><Item Index="0" ObjectRef="3"/></Items>
		<TreeItemBase Version="4"><Name>Root</Name></TreeItemBase>
	</BinTreeItem>
	<BinTreeItem ObjectID="3">
		<Items Version="1"><Item Index="0" ObjectRef="4"/><Item Index="1" ObjectRef="20"/></Items>
		<TreeItemBase Version="4"><Name>Zoom Pack</Name></TreeItemBase>
	</BinTreeItem>
	<TreeItem ObjectID="4">
		<TreeItemBase Version="4"><Name>Zoom In</Name><Data ObjectRef="5"/></TreeItemBase>
	</TreeItem>
	<FilterPresetItem ObjectID="5">
		<FilterPresets Version="1">
			<FilterPreset ObjectRef="6"/>
			<FilterPreset ObjectRef="10"/>
			<FilterPreset ObjectRef="14"/>
		</FilterPresets>
	</FilterPresetItem>
	<FilterPreset ObjectID="6">
		<FilterMatchName>AE.ADBE Motion</FilterMatchName>
		<Type>1</Type>
		<AnchorInPoint>254016000000</AnchorInPoint>
		<AnchorOutPoint>2794176000000</AnchorOutPoint>
		<Description>Punch in</Description>
		<Component ObjectRef="7"/>
	</FilterPreset>
	<VideoFilterComponent ObjectID="7">
		<Component Version="7">
			<Params Version="1"><Param Index="0" ObjectRef="8"/><Param Index="1" ObjectRef="9"/></Params>
			<DisplayName>Motion</DisplayName>
		</Component>
	</VideoFilterComponent>
	<VideoComponentParam ObjectID="8">
		<ParameterID>1</ParameterID>
		<Name>Position</Name>
		<StartKeyframe>-91445760000000000,0.75:0.25,0,0,0,0,0,0</StartKeyframe>
		<CurrentValue>0.75:0.25</CurrentValue>
	</VideoComponentParam>
	<VideoComponentParam ObjectID="9">
		<ParameterID>2</ParameterID>
		<Name>Scale</Name>
		<StartKeyframe>-91445760000000000,100.,0,0,0,0,0,0</StartKeyframe>
		<IsTimeVarying>true</IsTimeVarying>
		<Keyframes>254016000000,100.,0,0,0,0,0,0;508032000000,150.,5,0,0,0,0,0;</Keyframes>
	</VideoComponentParam>
	<FilterPreset ObjectID="10">
		<FilterMatchName>AE.ADBE Gaussian Blur 2</FilterMatchName>
		<Component ObjectRef="11"/>
	</FilterPreset>
	<VideoFilterComponent ObjectID="11">
		<Component Version="7">
			<Params Version="1"><Param Index="0" ObjectRef="12"/><Param Index="1" ObjectRef="13"/></Params>
			<DisplayName>Gaussian Blur</DisplayName>
		</Component>
	</VideoFilterComponent>
	<VideoComponentParam ObjectID="12">
		<ParameterID>1</ParameterID>
		<Name>Blurriness</Name>
		<StartKeyframe>-91445760000000000,25.,0,0,0,0,0,0</StartKeyframe>
		<IsTimeVarying>true</IsTimeVarying>
		<Keyframes>254016000000,40.,0,0,0,0,0,0;762048000000,0.,0,0,0,0,0,0;</Keyframes>
	</VideoComponentParam>
	<VideoComponentParam ObjectID="13">
		<ParameterID>3</ParameterID>
		<Name>Repeat Edge Pixels</Name>
		<CurrentValue>true</CurrentValue>
	</VideoComponentParam>
	<FilterPreset ObjectID="14">
		<FilterMatchName>AE.S_Shake</FilterMatchName>
		<Component ObjectRef="15"/>
	</FilterPreset>
	<VideoFilterComponent ObjectID="15">
		<Component Version="7"><DisplayName>S_Shake</DisplayName></Component>
	</VideoFilterComponent>
	<TreeItem ObjectID="20">
		<TreeItemBase Version="4"><Name>Only Plugin</Name><Data ObjectRef="21"/></TreeItemBase>
	</TreeItem>
	<FilterPresetItem ObjectID="21">
		<FilterPresets Version="1"><FilterPreset ObjectRef="22"/></FilterPresets>
	</FilterPresetItem>
	<FilterPreset ObjectID="22">
		<FilterMatchName>AE.BCC_Glitch</FilterMatchName>
		<Component ObjectRef="23"/>
	</FilterPreset>
	<VideoFilterComponent ObjectID="23">
		<Component Version="7"><DisplayName>BCC Glitch</DisplayName></Component>
	</VideoFilterComponent>
</PremiereData>
"#;

#[test]
fn premiere_presets_bring_motion_and_built_in_effects_and_report_plugins() {
    let read = prfpset::read(PACK).unwrap();
    assert_eq!(read.presets.len(), 1);
    let preset = &read.presets[0];
    assert_eq!(
        (preset.folder.clone(), preset.name.as_str()),
        (vec!["Zoom Pack".to_string()], "Zoom In")
    );
    assert_eq!(
        (preset.mode, preset.description.as_str()),
        (KeyframeMode::AnchorIn, "Punch in")
    );
    assert_eq!(preset.length, sec(10.0));
    // 위치는 프레임에 대한 비율, 비율의 키프레임은 시작 지점(1초)에서 잰다.
    assert!(preset.fixed.motion && !preset.fixed.opacity);
    assert_eq!(preset.effects.position, Some((14_400, 2_700)));
    let scale = preset.keyframes.of(Property::Scale);
    assert_eq!(times(scale), vec![sec(0.0), sec(1.0)]);
    assert_eq!((scale[0].value.0, scale[1].value.0), (1000, 1500));
    assert_eq!(scale[1].interp, katarina_core::keyframe::Interp::Bezier);
    // 가우시안 흐림: 흐림 정도 키프레임(0.1 단위)과 가장자리 픽셀 반복.
    assert_eq!(preset.fx.len(), 1);
    let blur = &preset.fx[0];
    assert_eq!(blur.kind, FxKind::GaussianBlur);
    assert_eq!(blur.values[2], 1);
    assert_eq!(times(&blur.keys[&0]), vec![sec(0.0), sec(2.0)]);
    assert_eq!((blur.keys[&0][0].value.0, blur.keys[&0][1].value.0), (400, 0));
    // 플러그인 효과는 빼고 알리고, 플러그인뿐인 사전 설정은 건너뛴다.
    assert_eq!(read.warnings.len(), 1, "{:?}", read.warnings);
    assert!(read.warnings[0].contains("Zoom Pack ▸ Zoom In") && read.warnings[0].contains("S_Shake (AE.S_Shake)"));
    assert_eq!(read.skipped.len(), 1);
    assert_eq!(read.skipped[0].name, "Only Plugin");
    assert_eq!(read.skipped[0].effects, vec!["BCC Glitch (AE.BCC_Glitch)".to_string()]);
}

#[test]
fn premiere_transform_maps_by_parameter_number_and_freezes_animation_it_cannot_follow() {
    // 빈 나무 없이 TreeItem만 있는 파일, 변형(Geometry2)의 매개변수는 번호 순서가 화면 순서와 다르다.
    let text = r#"<PremiereData Version="3">
	<TreeItem ObjectID="1"><TreeItemBase><Name>Slide</Name><Data ObjectRef="2"/></TreeItemBase></TreeItem>
	<FilterPresetItem ObjectID="2"><FilterPresets><FilterPreset ObjectRef="3"/></FilterPresets></FilterPresetItem>
	<FilterPreset ObjectID="3"><FilterMatchName>AE.ADBE Geometry2</FilterMatchName><Component ObjectRef="4"/></FilterPreset>
	<VideoFilterComponent ObjectID="4"><Component><Bypass>true</Bypass><Params>
		<Param Index="0" ObjectRef="10"/><Param Index="1" ObjectRef="11"/><Param Index="2" ObjectRef="12"/>
		<Param Index="3" ObjectRef="13"/><Param Index="4" ObjectRef="14"/><Param Index="5" ObjectRef="15"/>
		<Param Index="6" ObjectRef="16"/>
	</Params></Component></VideoFilterComponent>
	<VideoComponentParam ObjectID="10"><ParameterID>1</ParameterID><Name>Anchor Point</Name><CurrentValue>0.5:0.5</CurrentValue></VideoComponentParam>
	<VideoComponentParam ObjectID="11"><ParameterID>2</ParameterID><Name>Position</Name><Keyframes>0,0.25:0.5;254016000000,0.75:0.5;</Keyframes></VideoComponentParam>
	<VideoComponentParam ObjectID="12"><ParameterID>11</ParameterID><Name>Uniform Scale</Name><CurrentValue>false</CurrentValue></VideoComponentParam>
	<VideoComponentParam ObjectID="13"><ParameterID>3</ParameterID><Name>Scale Height</Name><CurrentValue>120.</CurrentValue></VideoComponentParam>
	<VideoComponentParam ObjectID="14"><ParameterID>7</ParameterID><Name>Rotation</Name><CurrentValue>15.</CurrentValue></VideoComponentParam>
	<VideoComponentParam ObjectID="15"><ParameterID>9</ParameterID><Name>Use Composition's Shutter Angle</Name><CurrentValue>false</CurrentValue></VideoComponentParam>
	<VideoComponentParam ObjectID="16"><ParameterID>10</ParameterID><Name>Shutter Angle</Name><CurrentValue>90.</CurrentValue></VideoComponentParam>
</PremiereData>"#;
    let read = prfpset::read(text).unwrap();
    assert_eq!(read.presets.len(), 1);
    let preset = &read.presets[0];
    assert_eq!((preset.name.as_str(), preset.folder.len()), ("Slide", 0));
    let fx = &preset.fx[0];
    assert_eq!(fx.kind, FxKind::Transform);
    assert!(!fx.enabled);
    // 기준점 50 %, 위치는 첫 키프레임(25 %, 50 %), 균일 비율 끔, 비율 높이 120, 회전 15°, 효과 셔터 각도 사용, 90°.
    assert_eq!(
        &fx.values[..],
        &[5000, 5000, 2500, 5000, 0, 1200, 1000, 0, 0, 150, 1000, 1, 900]
    );
    assert!(fx.keys.is_empty());
    // 길이는 마지막 키프레임까지.
    assert_eq!(preset.length, sec(1.0));
    assert_eq!(read.warnings.len(), 1, "{:?}", read.warnings);
    assert!(
        read.warnings[0].contains("Slide") && read.warnings[0].contains("Position"),
        "{:?}",
        read.warnings
    );
    // 프리미어 파일이 아니면 거부한다.
    assert!(prfpset::read("<Project/>").is_err());
    assert!(prfpset::read("<PremiereData Version=\"3\"/>").is_err());
}

fn builtin(name: &str) -> EffectPreset {
    builtin_presets().into_iter().find(|p| p.name == name).unwrap()
}

#[test]
fn previews_apply_the_preset_to_a_copy_and_span_its_animation() {
    let p = loaded();
    let v1 = clip_on(&p, "V1");
    // 흐림 인: 클립 구간만 남긴 계획에서 처음 1초가 움직인다. 프로젝트의 클립은 그대로다.
    let preview = p.preset_preview(v1, &builtin("흐림 인")).unwrap();
    assert_eq!(preview.plan.total_frames, 360);
    assert_eq!(preview.span, (SeqFrame(0), SeqFrame(30)));
    assert!(clip(&p, v1).fx.is_empty());
    // 흐림 아웃은 끝 1초(마지막 장까지), 움직이지 않는 비네트는 가운데 한 장이다.
    let out = p.preset_preview(v1, &builtin("흐림 아웃")).unwrap();
    assert_eq!(out.span, (SeqFrame(330), SeqFrame(359)));
    let still = p.preset_preview(v1, &builtin("부드러운 비네트")).unwrap();
    assert_eq!(still.span, (SeqFrame(180), SeqFrame(180)));
    // 소리 클립이나 영상 클립이 받을 것이 없는 사전 설정은 미리볼 수 없다.
    assert!(p.preset_preview(clip_on(&p, "A1"), &builtin("흐림 인")).is_none());
    let mut volume = EffectPreset::new("소리");
    volume.fixed.volume = true;
    assert!(p.preset_preview(v1, &volume).is_none());
    // 잠긴 트랙의 클립도 미리본다.
    let mut locked = p.clone();
    locked
        .apply(EditCommand::Track {
            track: track(&p, "V1"),
            change: katarina_core::TrackChange::Lock(true),
        })
        .unwrap();
    assert!(locked.preset_preview(v1, &builtin("흐림 인")).is_some());
}

#[test]
fn a_preset_dropped_on_empty_track_space_becomes_one_adjustment_layer_step() {
    let mut p = loaded();
    let steps = p.history().len();
    p.apply(EditCommand::PresetLayer {
        preset: Box::new(builtin("흐림 인")),
        at: SeqFrame(60),
        frames: 150,
        track: PlaceTrack::Track(track(&p, "V2")),
    })
    .unwrap();
    assert_eq!(p.history().len(), steps + 1);
    let items = p.synthetic_items();
    assert_eq!(items.len(), 1);
    assert_eq!(
        (items[0].kind, items[0].frames),
        (katarina_core::Synthetic::Adjustment, 150)
    );
    let layer = clip_on(&p, "V2");
    let placed = clip(&p, layer);
    assert_eq!(
        (placed.asset, placed.start, placed.frames),
        (items[0].id, SeqFrame(60), 150)
    );
    assert_eq!(placed.fx[0].kind, FxKind::GaussianBlur);
    assert_eq!(times(&placed.fx[0].keys[&0]), vec![sec(0.0), sec(1.0)]);
    assert_eq!(p.selection(), &[layer]);
    // 되돌리기 한 번에 레이어와 그 항목이 함께 사라진다.
    p.undo();
    assert!(p.synthetic_items().is_empty());
    assert!(
        p.sequence()
            .unwrap()
            .tracks()
            .find(|t| t.name == "V2")
            .unwrap()
            .clips()
            .is_empty()
    );
    // 맨 위 비디오 트랙 위에 놓으면 새 트랙에 간다.
    let tracks = p.sequence().unwrap().video_tracks().len();
    p.apply(EditCommand::PresetLayer {
        preset: Box::new(builtin("페이드 인")),
        at: SeqFrame(0),
        frames: 90,
        track: PlaceTrack::New,
    })
    .unwrap();
    let videos = p.sequence().unwrap().video_tracks();
    assert_eq!(videos.len(), tracks + 1);
    assert_eq!(videos.last().unwrap().clips()[0].frames, 90);
    // 영상 클립이 받을 것이 없으면 아무것도 만들지 않는다.
    let mut volume = EffectPreset::new("소리");
    volume.fixed.volume = true;
    let made = p.synthetic_items().len();
    assert!(
        p.apply(EditCommand::PresetLayer {
            preset: Box::new(volume),
            at: SeqFrame(0),
            frames: 90,
            track: PlaceTrack::Track(track(&p, "V2")),
        })
        .is_err()
    );
    assert_eq!(p.synthetic_items().len(), made);
}
