//! 고정 효과(모션·불투명도·볼륨): 바꾸기·되돌리기·끌기 합치기·저장, 그리고 겹쳐 그리는 렌더 계획.

use std::path::PathBuf;

use katarina_core::{
    AssetId, AudioStreamInfo, ClipId, EditCommand, EditError, EffectEdit, Effects, FrameRate, MediaInfo, MediaKind,
    PlaceTrack, Project, Property, SeqFrame, SrcFrame, Tick, TrackChange, TrackId, TransitionKind, VideoStreamInfo,
};

fn fps30() -> FrameRate {
    FrameRate::new(30, 1).unwrap()
}

/// `width × height` 원본(`pix_fmt`, 12초, 소리 있음).
fn media(name: &str, width: u32, height: u32, pix_fmt: &str) -> MediaInfo {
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
            width,
            height,
            pix_fmt: pix_fmt.into(),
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
    }
}

/// 1280×720 영상 하나를 V1·A1에 놓은 프로젝트.
fn loaded() -> Project {
    let mut p = Project::new();
    p.load_media(media("바다", 1280, 720, "yuv420p"));
    p
}

fn track(p: &Project, name: &str) -> TrackId {
    p.sequence().unwrap().tracks().find(|t| t.name == name).unwrap().id
}

fn clip_on(p: &Project, name: &str) -> ClipId {
    let seq = p.sequence().unwrap();
    seq.tracks().find(|t| t.name == name).unwrap().clips()[0].id
}

/// 원본을 가져와 V2의 `[at, at + frames)`에 놓는다(소리 없이).
fn place_on_v2(p: &mut Project, info: MediaInfo, at: i64, frames: i64) -> (AssetId, ClipId) {
    p.apply(EditCommand::Import(info)).unwrap();
    let asset = p.assets().last().unwrap().id;
    p.apply(EditCommand::Place {
        asset,
        source_in: Tick(0),
        frames,
        at: SeqFrame(at),
        video: Some(PlaceTrack::Track(track(p, "V2"))),
        audio: None,
        insert: false,
    })
    .unwrap();
    (asset, clip_on(p, "V2"))
}

fn set(p: &mut Project, clip: ClipId, effects: Effects, edit: EffectEdit) -> Result<(), EditError> {
    p.apply(EditCommand::SetEffects {
        clip,
        effects,
        edit,
        at: SeqFrame(0),
    })
}

fn effects_of(p: &Project, clip: ClipId) -> Effects {
    p.sequence().unwrap().clip(clip).unwrap().1.effects
}

#[test]
fn effects_are_changed_undone_clamped_kept_by_split_and_saved() {
    let mut p = loaded();
    let v1 = clip_on(&p, "V1");
    let half = Effects {
        scale: 500,
        position: Some((3200, 1800)),
        ..Effects::default()
    };
    set(&mut p, v1, half, EffectEdit::Motion).unwrap();
    assert_eq!(p.history().last().unwrap().label, "모션 변경");
    assert_eq!(effects_of(&p, v1), half);
    // 같은 값이면 바꾸지 않고, 범위 밖의 값은 범위 안으로 맞춘다.
    assert_eq!(set(&mut p, v1, half, EffectEdit::Motion), Err(EditError::Unchanged));
    let loud = Effects {
        volume: 500,
        opacity: -10,
        ..half
    };
    set(&mut p, v1, loud, EffectEdit::Volume).unwrap();
    assert_eq!((effects_of(&p, v1).volume, effects_of(&p, v1).opacity), (150, 0));
    p.undo();
    assert_eq!(effects_of(&p, v1), half);
    // 나눈 두 조각은 같은 효과를 갖는다.
    p.apply(EditCommand::AddEdit { at: SeqFrame(100) }).unwrap();
    let seq = p.sequence().unwrap();
    assert!(seq.video_tracks()[0].clips().iter().all(|c| c.effects == half));
    // 저장했다 열어도 남고, 기본값인 클립은 효과를 저장하지 않는다.
    let json = p.to_json();
    assert_eq!(json.matches("\"effects\"").count(), 2, "{json}");
    let reopened = Project::from_json(&json).unwrap();
    assert_eq!(reopened.sequence(), p.sequence());
    // 잠긴 트랙의 클립은 바꾸지 않는다.
    let v1_track = track(&p, "V1");
    p.apply(EditCommand::Track {
        track: v1_track,
        change: TrackChange::Lock(true),
    })
    .unwrap();
    let first = clip_on(&p, "V1");
    assert_eq!(
        set(&mut p, first, Effects::default(), EffectEdit::Reset),
        Err(EditError::TrackLocked(v1_track))
    );
}

#[test]
fn a_drag_becomes_one_history_step() {
    let mut p = loaded();
    let v1 = clip_on(&p, "V1");
    let steps = p.history().len();
    for scale in [1010, 1020, 1050, 1100] {
        p.apply_continuing(EditCommand::SetEffects {
            clip: v1,
            effects: Effects {
                scale,
                ..Effects::default()
            },
            edit: EffectEdit::Motion,
            at: SeqFrame(0),
        })
        .unwrap();
    }
    // 첫 변경은 새 단계를 만들고, 그 뒤의 변경은 그 단계에 합쳐진다.
    assert_eq!(p.history().len(), steps + 1);
    assert_eq!(effects_of(&p, v1).scale, 1100);
    assert!(p.is_dirty());
    p.undo();
    assert_eq!(effects_of(&p, v1), Effects::default());
    // 다른 이름의 변경은 합치지 않는다.
    p.redo();
    p.apply_continuing(EditCommand::SetEffects {
        clip: v1,
        effects: Effects {
            scale: 1100,
            opacity: 500,
            ..Effects::default()
        },
        edit: EffectEdit::Opacity,
        at: SeqFrame(0),
    })
    .unwrap();
    assert_eq!(p.history().len(), steps + 2);
}

#[test]
fn the_plan_stacks_layers_only_where_the_top_clip_does_not_cover_the_screen() {
    let mut p = loaded();
    let (_, v2) = place_on_v2(&mut p, media("하늘", 1280, 720, "yuv420p"), 60, 120);
    // 다 가리는 V2 클립은 그것만 그린다(지금과 같다).
    let plan = p.render_plan().unwrap();
    assert!(plan.segments.iter().all(|s| s.stack.is_none()));
    assert!(plan.stacks.is_empty());

    // V2를 반으로 줄이면 V2가 있는 동안 V1 위에 V2를 얹는다.
    let small = Effects {
        scale: 500,
        ..Effects::default()
    };
    set(&mut p, v2, small, EffectEdit::Motion).unwrap();
    let plan = p.render_plan().unwrap();
    let spans: Vec<(i64, i64, Option<usize>)> = plan
        .segments
        .iter()
        .map(|s| (s.seq_start.0, s.seq_end().0, s.stack))
        .collect();
    assert_eq!(spans, [(0, 60, None), (60, 180, Some(0)), (180, 360, None)]);
    let stack = &plan.stacks[0];
    assert!(stack.covered, "V1 covers the screen under V2");
    let v1_asset = p.assets()[0].id;
    let layers: Vec<(AssetId, i64, Effects)> = stack.layers.iter().map(|l| (l.asset, l.shift, l.effects)).collect();
    // 아래부터: V1(원본 60에서 시작, V2의 원본 0보다 60 뒤), V2.
    let v2_asset = p.assets()[1].id;
    assert_eq!(layers, [(v1_asset, 60, Effects::default()), (v2_asset, 0, small)]);
    // 구간을 잘라도 층의 원본 위치는 맞다.
    let tail = plan.tail_from(SeqFrame(100));
    assert_eq!((tail[0].src_in, tail[0].stack), (SrcFrame(40), Some(0)));
    assert_eq!(stack.layers[0].src_in(&tail[0]), SrcFrame(100));
    let still = plan.frame_at(SeqFrame(150)).unwrap();
    assert_eq!((still.stack, stack.layers[0].src_in(&still)), (Some(0), SrcFrame(150)));
    let range = plan.slice(SeqFrame(90), SeqFrame(120));
    assert_eq!(range.segments[0].stack, Some(0));
    assert_eq!(range.stacks, plan.stacks);

    // V1을 쓰지 않으면 아래는 검은 바탕이다(다 가리지 않는다).
    let v1 = clip_on(&p, "V1");
    p.apply(EditCommand::Enable { clips: vec![v1] }).unwrap();
    let plan = p.render_plan().unwrap();
    let stack = &plan.stacks[plan.segments[1].stack.unwrap()];
    assert!(!stack.covered);
    assert_eq!(stack.layers.len(), 1);
}

#[test]
fn transparent_parts_wrong_aspect_and_see_through_fades_show_the_track_below() {
    // 화면 비율이 다른 원본(4:3)과 투명한 부분이 있는 원본(PNG 같은 rgba)은 아래 트랙이 비친다.
    for info in [media("네모", 1024, 768, "yuv420p"), media("로고", 1280, 720, "rgba")] {
        let mut p = loaded();
        place_on_v2(&mut p, info, 0, 30);
        let plan = p.render_plan().unwrap();
        assert_eq!(plan.segments[0].stack, Some(0));
        assert_eq!(plan.stacks[0].layers.len(), 2);
    }
    // 아래 트랙이 없으면 지금처럼 그 클립만 그린다(남는 곳은 검정).
    let mut p = Project::new();
    p.load_media(media("네모", 1024, 768, "yuv420p"));
    p.apply(EditCommand::Import(media("바다", 1280, 720, "yuv420p")))
        .unwrap();
    let plan = p.render_plan().unwrap();
    assert!(plan.stacks.is_empty());

    // V2 클립 끝의 교차 디졸브는 아래 V1이 비치고, 검정으로 물들이기는 검정을 거친다.
    let mut p = loaded();
    let (_, v2) = place_on_v2(&mut p, media("하늘", 1280, 720, "yuv420p"), 60, 120);
    p.apply(EditCommand::ApplyTransition {
        kind: TransitionKind::CrossDissolve,
        at: SeqFrame(180),
        clips: vec![v2],
    })
    .unwrap();
    let plan = p.render_plan().unwrap();
    let fading: Vec<(i64, i64, bool)> = plan
        .segments
        .iter()
        .map(|s| (s.seq_start.0, s.seq_end().0, s.stack.is_some()))
        .collect();
    assert!(fading.contains(&(150, 180, true)), "{fading:?}");
    // 고른 클립에 적용하면 양 끝에 걸린다: 150–180은 사라지는 쪽이다.
    let at = plan.frame_at(SeqFrame(150)).unwrap();
    let layer = plan.stacks[at.stack.unwrap()].layers[1];
    assert!(layer.fade.is_some_and(|f| f.out && !f.black));
    let fades = p.sequence().unwrap().video_tracks()[1]
        .transitions()
        .iter()
        .map(|t| t.id)
        .collect();
    p.apply(EditCommand::SetTransitionKind {
        transitions: fades,
        kind: TransitionKind::DipToBlack,
    })
    .unwrap();
    assert!(p.render_plan().unwrap().stacks.is_empty());
}

#[test]
fn sound_segments_carry_the_clip_volume() {
    let mut p = loaded();
    let a1 = clip_on(&p, "A1");
    let quiet = Effects {
        volume: -60,
        ..Effects::default()
    };
    set(&mut p, a1, quiet, EffectEdit::Volume).unwrap();
    assert_eq!(p.history().last().unwrap().label, "볼륨 변경");
    let plan = p.render_plan().unwrap();
    assert_eq!(plan.audio[0].segments[0].effects.volume, -60);
    // 영상은 볼륨과 상관없이 그대로다.
    assert!(plan.stacks.is_empty());
}

fn toggle(p: &mut Project, clip: ClipId, property: Property, at: i64) -> Result<(), EditError> {
    p.apply(EditCommand::ToggleAnimation {
        clip,
        property,
        at: SeqFrame(at),
    })
}

fn set_at(p: &mut Project, clip: ClipId, effects: Effects, at: i64) -> Result<(), EditError> {
    p.apply(EditCommand::SetEffects {
        clip,
        effects,
        edit: EffectEdit::Motion,
        at: SeqFrame(at),
    })
}

fn value(p: &Project, clip: ClipId, at: i64) -> Effects {
    let seq = p.sequence().unwrap();
    seq.clip(clip).unwrap().1.effects_at(SeqFrame(at), fps30())
}

#[test]
fn keyframes_change_values_over_time_and_stay_on_the_content() {
    let mut p = loaded();
    let v1 = clip_on(&p, "V1");
    // 시계가 꺼진 속성에는 키프레임을 넣을 수 없다.
    assert_eq!(
        p.apply(EditCommand::ToggleKeyframe {
            clip: v1,
            property: Property::Scale,
            at: SeqFrame(0)
        }),
        Err(EditError::NotAnimated)
    );
    // 0에서 시계를 켜면 지금 값(100%)으로 첫 키프레임, 90에서 50%로 바꾸면 두 번째 키프레임.
    toggle(&mut p, v1, Property::Scale, 0).unwrap();
    assert_eq!(p.history().last().unwrap().label, "애니메이션 전환");
    let half = Effects {
        scale: 500,
        ..value(&p, v1, 90)
    };
    set_at(&mut p, v1, half, 90).unwrap();
    let keys: Vec<(i64, i32)> = p
        .sequence()
        .unwrap()
        .clip(v1)
        .unwrap()
        .1
        .keyframes
        .scale
        .iter()
        .map(|k| (fps30().tick_to_frame(k.at), k.value.0))
        .collect();
    assert_eq!(keys, [(0, 1000), (90, 500)]);
    // 사이는 선형, 앞뒤는 끝 값. 시계가 꺼진 다른 속성은 고정값이다.
    assert_eq!(value(&p, v1, 45).scale, 750);
    assert_eq!(value(&p, v1, 200).scale, 500);
    let turned = Effects {
        rotation: 100,
        ..value(&p, v1, 45)
    };
    set_at(&mut p, v1, turned, 45).unwrap();
    assert_eq!(p.sequence().unwrap().clip(v1).unwrap().1.effects.rotation, 100);
    assert_eq!(p.sequence().unwrap().clip(v1).unwrap().1.keyframes.scale.len(), 2);

    // ◆: 45에 넣고(지금 값 750), 다시 누르면 뺀다.
    let key = |p: &mut Project, at| {
        p.apply(EditCommand::ToggleKeyframe {
            clip: v1,
            property: Property::Scale,
            at: SeqFrame(at),
        })
    };
    key(&mut p, 45).unwrap();
    assert_eq!(p.history().last().unwrap().label, "키프레임 추가/제거");
    assert_eq!(p.sequence().unwrap().clip(v1).unwrap().1.keyframes.scale.len(), 3);
    key(&mut p, 45).unwrap();
    assert_eq!(p.sequence().unwrap().clip(v1).unwrap().1.keyframes.scale.len(), 2);

    // 클립을 옮겨도 키프레임은 영상 내용에 붙어 따라간다.
    p.apply(EditCommand::Move {
        clips: vec![v1],
        delta: 30,
        video_tracks: 0,
        audio_tracks: 0,
        insert: false,
        copy: false,
    })
    .unwrap();
    assert_eq!(value(&p, v1, 75).scale, 750);

    // 저장했다 열어도 남는다.
    let reopened = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(reopened.sequence(), p.sequence());

    // 렌더 계획: 키프레임이 있는 클립은 겹쳐 그리고, 키프레임을 원본 프레임으로 센다.
    let plan = p.render_plan().unwrap();
    let segment = plan.frame_at(SeqFrame(60)).unwrap();
    let layer = plan.stacks[segment.stack.unwrap()].layers[0];
    let animation = &plan.animations[layer.animation.unwrap()];
    assert_eq!(animation.of(Property::Scale), [(0, (1000, 0)), (90, (500, 0))]);
    assert!(animation.changes_picture());

    // 45(옮긴 뒤 75)에서 시계를 끄면 그 값이 남고 키프레임이 사라진다.
    toggle(&mut p, v1, Property::Scale, 75).unwrap();
    let clip = p.sequence().unwrap().clip(v1).unwrap().1.clone();
    assert_eq!((clip.effects.scale, clip.keyframes.scale.len()), (750, 0));
}

#[test]
fn sound_keyframes_only_touch_the_sound() {
    let mut p = loaded();
    let a1 = clip_on(&p, "A1");
    toggle(&mut p, a1, Property::Volume, 0).unwrap();
    p.apply(EditCommand::SetEffects {
        clip: a1,
        effects: Effects {
            volume: -200,
            ..Effects::default()
        },
        edit: EffectEdit::Volume,
        at: SeqFrame(300),
    })
    .unwrap();
    assert_eq!(value(&p, a1, 150).volume, -100);
    let plan = p.render_plan().unwrap();
    assert!(plan.stacks.is_empty(), "the picture is unchanged");
    let animation = &plan.animations[plan.audio[0].segments[0].animation.unwrap()];
    assert_eq!(animation.of(Property::Volume), [(0, (0, 0)), (300, (-200, 0))]);
    assert!(!animation.changes_picture());
}

#[test]
fn the_frame_size_changes_and_positions_keep_their_place_in_the_picture() {
    let mut p = loaded();
    let v1 = clip_on(&p, "V1");
    // 오른쪽 위의 작은 그림(가운데 960, 180)과 위치 키프레임.
    let small = Effects {
        scale: 500,
        position: Some((9600, 1800)),
        ..Effects::default()
    };
    set(&mut p, v1, small, EffectEdit::Motion).unwrap();
    let frame_size = |width, height, scale_motion| EditCommand::SequenceSettings {
        name: String::new(),
        width,
        height,
        sample_rate: 48_000,
        scale_motion,
        sdr: Default::default(),
    };
    // 홀수·너무 작은 크기는 거부하고, 같은 크기면 바꿀 것이 없다.
    assert_eq!(p.apply(frame_size(721, 1280, true)), Err(EditError::BadFrameSize));
    assert_eq!(p.apply(frame_size(8, 8, true)), Err(EditError::BadFrameSize));
    assert_eq!(p.apply(frame_size(1280, 720, true)), Err(EditError::Unchanged));
    // 1280×720 → 720×1280(세로). 옛 화면이 새 화면 안에 들어가는 배율(0.5625)로 가운데 기준으로 옮긴다.
    p.apply(frame_size(720, 1280, true)).unwrap();
    assert_eq!(p.history().last().unwrap().label, "시퀀스 설정");
    let output = p.sequence().unwrap().output();
    assert_eq!((output.width, output.height), (720, 1280));
    assert_eq!(effects_of(&p, v1).position, Some((5400, 5388)));
    assert_eq!(effects_of(&p, v1).scale, 500, "scale is relative to the fitted size");
    assert_eq!(p.render_plan().unwrap().output.width, 720);
    // 옮기지 않으면 위치(픽셀)는 그대로다.
    p.undo();
    p.apply(frame_size(720, 1280, false)).unwrap();
    assert_eq!(effects_of(&p, v1).position, Some((9600, 1800)));
    p.undo();
    assert_eq!(p.sequence().unwrap().output().width, 1280);
    // 이름과 오디오 샘플 레이트도 바꾼다. 범위 밖의 샘플 레이트는 거부한다.
    let settings = |name: &str, sample_rate| EditCommand::SequenceSettings {
        name: name.into(),
        width: 1280,
        height: 720,
        sample_rate,
        scale_motion: true,
        sdr: Default::default(),
    };
    assert_eq!(p.apply(settings("", 4_000)), Err(EditError::BadSampleRate));
    p.apply(settings("세로 쇼츠", 44_100)).unwrap();
    let seq = p.sequence().unwrap();
    assert_eq!((seq.name.as_str(), seq.sample_rate()), ("세로 쇼츠", 44_100));
    assert_eq!(p.render_plan().unwrap().sample_rate, 44_100);
}

#[test]
fn sequence_color_management_picks_how_hdr_and_log_media_become_sdr() {
    use katarina_core::{ColorSpace, Hdr, HlgSdr, SdrConversion};
    let mut info = media("휴대폰", 1280, 720, "yuv420p10le");
    info.video.as_mut().unwrap().hdr = Some(Hdr::Hlg);
    let mut p = Project::new();
    p.load_media(info);
    let hdr = |p: &Project| p.render_plan().unwrap().assets[0].info.video.as_ref().unwrap().hdr;
    // 기본값: 미디어 자동 톤 매핑이 켜져 있고 HLG는 OOTF로 바꾼다.
    assert_eq!(p.sequence().unwrap().sdr(), SdrConversion::default());
    assert_eq!(hdr(&p), Some(Hdr::Hlg));
    let settings = |sdr| EditCommand::SequenceSettings {
        name: String::new(),
        width: 1280,
        height: 720,
        sample_rate: 48_000,
        scale_motion: true,
        sdr,
    };
    let bt2446 = SdrConversion {
        tone_map: true,
        hlg: HlgSdr::Bt2446,
    };
    p.apply(settings(bt2446)).unwrap();
    assert_eq!(p.history().last().unwrap().label, "시퀀스 설정");
    assert_eq!(hdr(&p), Some(Hdr::HlgBt2446));
    // 톤 매핑을 끄면 HLG 방법과 상관없이 자른다. 같은 설정이면 바꿀 것이 없다.
    let off = SdrConversion {
        tone_map: false,
        ..bt2446
    };
    p.apply(settings(off)).unwrap();
    assert_eq!(hdr(&p), Some(Hdr::Unmapped(ColorSpace::Rec2100Hlg)));
    assert_eq!(p.apply(settings(off)), Err(EditError::Unchanged));
    p.undo();
    p.undo();
    assert_eq!(hdr(&p), Some(Hdr::Hlg));
    // 로그는 톤 매핑만, SDR 색 공간은 그대로다.
    assert_eq!(
        Hdr::Space(ColorSpace::VLogVGamut).managed(off),
        Hdr::Unmapped(ColorSpace::VLogVGamut)
    );
    assert_eq!(
        Hdr::Space(ColorSpace::VLogVGamut).managed(bt2446),
        Hdr::Space(ColorSpace::VLogVGamut)
    );
    assert_eq!(
        Hdr::Space(ColorSpace::P3D65).managed(off),
        Hdr::Space(ColorSpace::P3D65)
    );
    assert_eq!(Hdr::Pq { peak_nits: 4000 }.managed(bt2446), Hdr::Pq { peak_nits: 4000 });
}

#[test]
fn keyframes_hold_ease_move_and_delete() {
    use katarina_core::keyframe::Interp;
    use katarina_core::keyframe_edit::{KeyChange, KeyRef, KeyTarget};
    let mut p = loaded();
    let v1 = clip_on(&p, "V1");
    toggle(&mut p, v1, Property::Opacity, 0).unwrap();
    let half = Effects {
        opacity: 500,
        ..value(&p, v1, 30)
    };
    set_at(&mut p, v1, half, 30).unwrap();
    let key = |at: i64| KeyRef {
        clip: v1,
        target: KeyTarget::Intrinsic(Property::Opacity),
        at: fps30().frame_to_tick(at),
    };
    let opacity = |p: &Project, f: i64| value(p, v1, f).opacity;

    // 홀드: 다음 키프레임 바로 앞까지 앞 값. 그림 계획에도 계단으로.
    p.apply(EditCommand::SetInterpolation {
        keys: vec![key(0)],
        interp: Interp::Hold,
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "키프레임 보간");
    assert_eq!((opacity(&p, 15), opacity(&p, 29), opacity(&p, 30)), (1000, 1000, 500));
    let plan = p.render_plan().unwrap();
    let points = plan.animations[0].of(Property::Opacity).to_vec();
    assert!(
        points.contains(&(29, (1000, 0))) && points.contains(&(30, (500, 0))),
        "{points:?}"
    );

    // 베지어 둘: 가운데는 반, 처음은 느리다. 그림 계획은 프레임마다의 점.
    p.apply(EditCommand::SetInterpolation {
        keys: vec![key(0), key(30)],
        interp: Interp::Bezier,
    })
    .unwrap();
    assert_eq!(opacity(&p, 15), 750);
    // 선형이면 950.
    assert!(opacity(&p, 3) > 970, "{}", opacity(&p, 3));
    let plan = p.render_plan().unwrap();
    assert!(plan.animations[0].of(Property::Opacity).len() >= 29);

    // 영향은 0.01–1로 맞춘다.
    p.apply(EditCommand::SetKeyframe {
        key: key(0),
        change: KeyChange {
            out_influence: Some(5000),
            ..KeyChange::default()
        },
    })
    .unwrap();
    let k = p.sequence().unwrap().clip(v1).unwrap().1.keyframes.opacity[0];
    assert_eq!(k.out_influence, 1000);

    // 옮기기: 10프레임 뒤로. 클립 밖으로는 안 된다.
    p.apply(EditCommand::MoveKeyframes {
        keys: vec![key(30)],
        delta: 10,
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "키프레임 이동");
    assert_eq!(opacity(&p, 40), 500);
    assert_eq!(
        p.apply(EditCommand::MoveKeyframes {
            keys: vec![key(40)],
            delta: 1000,
        }),
        Err(EditError::KeyframeOutsideClip)
    );

    // 지우기: 마지막 키프레임의 값이 고정 값으로 남는다.
    p.apply(EditCommand::DeleteKeyframe { key: key(40) }).unwrap();
    p.apply(EditCommand::DeleteKeyframe { key: key(0) }).unwrap();
    let c = p.sequence().unwrap().clip(v1).unwrap().1.clone();
    assert!(c.keyframes.opacity.is_empty());
    assert_eq!(c.effects.opacity, 1000);
}

#[test]
fn clip_volume_moves_the_level_and_every_volume_key() {
    let mut p = loaded();
    let a1 = clip_on(&p, "A1");
    let v1 = clip_on(&p, "V1");
    toggle(&mut p, a1, Property::Volume, 0).unwrap();
    p.apply(EditCommand::AdjustClipVolume {
        clips: vec![v1, a1],
        delta: 10,
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "클립 볼륨 높이기");
    let c = p.sequence().unwrap().clip(a1).unwrap().1.clone();
    assert_eq!((c.effects.volume, c.keyframes.volume[0].value.0), (10, 10));
    // 범위 끝에서 멈춘다.
    p.apply(EditCommand::AdjustClipVolume {
        clips: vec![a1],
        delta: 1000,
    })
    .unwrap();
    assert_eq!(p.sequence().unwrap().clip(a1).unwrap().1.effects.volume, 150);
    // 영상 클립만 고르면 거부한다.
    assert!(
        p.apply(EditCommand::AdjustClipVolume {
            clips: vec![v1],
            delta: -10,
        })
        .is_err()
    );
}

/// 영상 클립의 효과 종류들.
fn fx_kinds(p: &Project, clip: ClipId) -> Vec<katarina_core::FxKind> {
    p.sequence()
        .unwrap()
        .clip(clip)
        .unwrap()
        .1
        .fx
        .iter()
        .map(|f| f.kind)
        .collect()
}

#[test]
fn attributes_are_pasted_onto_other_clips_and_removed_back_to_defaults() {
    use katarina_core::FxKind;
    use katarina_core::attributes::Attributes;
    let mut p = loaded();
    let (_, v2) = place_on_v2(&mut p, media("산", 1920, 1080, "yuv420p"), 0, 90);
    let v1 = clip_on(&p, "V1");
    let a1 = clip_on(&p, "A1");
    // V1에 비율 50%·불투명도 40%·흐림, A1에 볼륨 -6dB·앰프.
    let motion = Effects {
        scale: 500,
        ..Effects::default()
    };
    set(&mut p, v1, motion, EffectEdit::Motion).unwrap();
    let faded = Effects {
        opacity: 400,
        ..effects_of(&p, v1)
    };
    set(&mut p, v1, faded, EffectEdit::Opacity).unwrap();
    let quiet = Effects {
        volume: -60,
        ..effects_of(&p, a1)
    };
    set(&mut p, a1, quiet, EffectEdit::Volume).unwrap();
    for (clip, kind) in [(v1, FxKind::GaussianBlur), (a1, FxKind::Amplify)] {
        p.apply(EditCommand::ApplyFx {
            clips: vec![clip],
            kind,
        })
        .unwrap();
    }
    p.apply(EditCommand::ToggleAnimation {
        clip: v1,
        property: Property::Scale,
        at: SeqFrame(30),
    })
    .unwrap();
    let clipboard = p.sequence().unwrap().copy(&[v1]);
    // 모션과 흐림만 V2에 붙인다(불투명도는 그대로).
    let what = Attributes {
        motion: true,
        effects: vec![FxKind::GaussianBlur],
        ..Attributes::default()
    };
    p.apply(EditCommand::PasteAttributes {
        clips: vec![v2],
        clipboard: clipboard.clone(),
        what,
        scale_times: false,
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "특성 붙여넣기");
    let pasted = effects_of(&p, v2);
    assert_eq!((pasted.scale, pasted.opacity), (500, 1000));
    assert_eq!(fx_kinds(&p, v2), [FxKind::GaussianBlur]);
    // 키프레임은 클립 시작에서 같은 거리(1초)에 놓인다.
    let keys = p
        .sequence()
        .unwrap()
        .clip(v2)
        .unwrap()
        .1
        .keyframes
        .of(Property::Scale)
        .to_vec();
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].at, fps30().frame_to_tick(30));
    // 특성 제거: V1의 모션과 불투명도는 기본값이 되고, 연결된 A1의 볼륨과 앰프도 지워진다.
    let all = Attributes {
        motion: true,
        opacity: true,
        time_remap: true,
        volume: true,
        channel_volume: true,
        panner: true,
        effects: vec![FxKind::GaussianBlur, FxKind::Amplify],
    };
    p.apply(EditCommand::RemoveAttributes {
        clips: vec![v1],
        what: all.clone(),
    })
    .unwrap();
    assert_eq!(effects_of(&p, v1), Effects::default());
    assert_eq!(effects_of(&p, a1).volume, 0);
    assert!(fx_kinds(&p, v1).is_empty() && fx_kinds(&p, a1).is_empty());
    let v1_clip = p.sequence().unwrap().clip(v1).unwrap().1.clone();
    assert!(v1_clip.keyframes.is_empty());
    assert_eq!(
        p.apply(EditCommand::RemoveAttributes {
            clips: vec![v1],
            what: all,
        }),
        Err(EditError::Unchanged)
    );
    p.undo();
    assert_eq!(effects_of(&p, v1).scale, 500);
}
