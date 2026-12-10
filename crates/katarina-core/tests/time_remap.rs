//! 시간 다시 매기기(프리미어와 같은 규칙): 원본에 붙는 키프레임, 구간마다의 속도, 속도 전환, 클립 길이, 렌더 조각.

use std::path::PathBuf;

use katarina_core::{
    AudioStreamInfo, ClipId, EditCommand, EditError, FrameRate, MediaInfo, MediaKind, Project, ProjectFileError,
    SeqFrame, Tick, VideoStreamInfo,
};

/// 30fps 10초(300프레임) 영상을 V1·A1에 놓은 프로젝트와 V1 클립.
fn project() -> (Project, ClipId) {
    let mut p = Project::new();
    p.load_media(MediaInfo {
        path: PathBuf::from("/videos/run.mp4"),
        kind: MediaKind::Movie,
        frame_rate: FrameRate::new(30, 1).unwrap(),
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

fn rate() -> FrameRate {
    FrameRate::new(30, 1).unwrap()
}

/// 원본 프레임 수만큼의 틱.
fn frames(n: i64) -> Tick {
    rate().frame_to_tick(n)
}

/// (시작, 길이, 클립 시간 `t`에 보이는 원본 프레임(소수)).
fn clip(p: &Project, id: ClipId) -> katarina_core::Clip {
    p.sequence().unwrap().clip(id).unwrap().1.clone()
}

fn source_frame(p: &Project, id: ClipId, t: i64) -> f64 {
    let c = clip(p, id);
    let s = c.source_at(SeqFrame(c.start.0 + t), rate());
    s.0 as f64 / frames(1).0 as f64
}

/// 재생 헤드 `at`이 든 구간의 속도를 바꾼다(효과 컨트롤처럼).
fn speed(p: &mut Project, id: ClipId, at: i64, percent: u32) -> Result<(), EditError> {
    let c = clip(p, id);
    let segment = c.remap.as_ref().unwrap().segment_at(c.key_time(SeqFrame(at), rate()));
    p.apply(EditCommand::SetRemapSpeed {
        clip: id,
        segment,
        speed: percent * 100,
    })
}

#[test]
fn speeds_change_per_segment_and_the_clip_keeps_its_source_end() {
    let (mut p, v1) = project();
    p.apply(EditCommand::ToggleRemap {
        clip: v1,
        at: SeqFrame(60),
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "시간 다시 매기기");
    let remap = clip(&p, v1).remap.unwrap();
    assert_eq!(remap.keys.len(), 1);
    assert_eq!(remap.keys[0].at, frames(60));
    assert_eq!(clip(&p, v1).frames, 300);

    // 키프레임 뒤 구간을 200%로: 뒤 240프레임이 120이 되고, 원본 끝은 그대로다.
    speed(&mut p, v1, 100, 200).unwrap();
    assert_eq!(clip(&p, v1).frames, 180);
    assert_eq!(source_frame(&p, v1, 70), 80.0);
    assert_eq!(clip(&p, v1).source_out(rate()), frames(300));
    // 소리는 그대로다.
    let a1 = &p.sequence().unwrap().audio_tracks()[0].clips()[0];
    assert_eq!(a1.frames, 300);

    // 앞 구간을 50%로: 원본 60프레임이 120프레임이 된다. 키프레임은 같은 원본 프레임에 있다.
    speed(&mut p, v1, 0, 50).unwrap();
    assert_eq!(clip(&p, v1).frames, 240);
    assert_eq!(source_frame(&p, v1, 30), 15.0);
    assert_eq!(source_frame(&p, v1, 130), 80.0);
    let c = clip(&p, v1);
    assert_eq!(c.key_frame(frames(60), rate()), SeqFrame(120));

    // 키프레임을 빼면 앞 속도(50%)가 끝까지다.
    p.apply(EditCommand::ToggleRemapKey {
        clip: v1,
        at: SeqFrame(120),
    })
    .unwrap();
    assert!(clip(&p, v1).remap.unwrap().keys.is_empty());
    assert_eq!(clip(&p, v1).frames, 600);
    // 시계를 끄면 100%로 돌아간다.
    p.apply(EditCommand::ToggleRemap {
        clip: v1,
        at: SeqFrame(0),
    })
    .unwrap();
    assert!(clip(&p, v1).remap.is_none());
    assert_eq!(clip(&p, v1).frames, 300);
    p.undo();
    p.undo();
    assert_eq!(clip(&p, v1).frames, 240);
}

#[test]
fn a_ramp_changes_speed_gradually_and_render_runs_follow_the_clip() {
    let (mut p, v1) = project();
    p.apply(EditCommand::ToggleRemap {
        clip: v1,
        at: SeqFrame(30),
    })
    .unwrap();
    speed(&mut p, v1, 40, 300).unwrap();
    // 30 + 270/3.
    assert_eq!(clip(&p, v1).frames, 120);
    p.apply(EditCommand::SetRemapRamp {
        clip: v1,
        at: SeqFrame(30),
        ramp: 12,
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "속도 전환");
    // 전환 12프레임이 원본 12·(1+3)/2 = 24프레임을 쓰고, 남은 246프레임은 300%로 82프레임.
    assert_eq!(clip(&p, v1).frames, 30 + 12 + 82);
    // 전환 동안 한 프레임에 읽는 원본이 1에서 3으로 고르게 늘어난다.
    let steps: Vec<f64> = (30..42)
        .map(|t| source_frame(&p, v1, t + 1) - source_frame(&p, v1, t))
        .collect();
    assert!(steps.windows(2).all(|w| w[1] > w[0]), "{steps:?}");
    assert!(
        (steps[0] - 1.0).abs() < 0.2 && (steps[11] - 3.0).abs() < 0.2,
        "{steps:?}"
    );

    // 렌더 조각: 빈틈 없이 클립을 덮고, 조각의 속도로 읽은 원본이 클립과 반 프레임 안에서 맞는다.
    let c = clip(&p, v1);
    let runs = c.remap.as_ref().unwrap().runs(c.source_in, c.frames, rate());
    assert_eq!(runs.first().unwrap().from, 0);
    assert_eq!(runs.last().unwrap().to, c.frames);
    assert!(runs.windows(2).all(|w| w[0].to == w[1].from));
    assert!(runs.len() < 10, "{}", runs.len());
    for r in &runs {
        for t in r.from..r.to {
            let read = r.source.0 as f64 + (t - r.from) as f64 * frames(1).0 as f64 * f64::from(r.speed) / 10_000.0;
            let exact = source_frame(&p, v1, t) * frames(1).0 as f64;
            assert!((read - exact).abs() < frames(1).0 as f64 / 2.0, "frame {t}");
        }
    }
    // 렌더 계획은 조각마다 구간을 나눈다.
    let plan = p.render_plan().unwrap();
    let timed = plan.segments.iter().filter(|s| s.timing.is_some()).count();
    assert_eq!(timed, runs.len());
}

#[test]
fn remapping_stays_off_audio_and_speed_changed_clips_and_never_covers_the_next_clip() {
    let (mut p, v1) = project();
    let a1 = p.sequence().unwrap().audio_tracks()[0].clips()[0].id;
    assert_eq!(
        p.apply(EditCommand::ToggleRemap {
            clip: a1,
            at: SeqFrame(0)
        }),
        Err(EditError::NotRemappable)
    );
    // 뒤에 클립이 있으면 그 앞까지만 늘어나고, 짧아지면 빈 곳이 생긴다.
    p.apply(EditCommand::AddEdit { at: SeqFrame(150) }).unwrap();
    p.apply(EditCommand::ToggleRemap {
        clip: v1,
        at: SeqFrame(0),
    })
    .unwrap();
    speed(&mut p, v1, 0, 50).unwrap();
    assert_eq!(clip(&p, v1).frames, 150);
    speed(&mut p, v1, 0, 200).unwrap();
    assert_eq!(clip(&p, v1).frames, 38);
    // 시간 다시 매기기를 쓰는 클립은 속도/지속 시간을 바꿀 수 없다.
    let set_speed = |p: &mut Project| {
        p.apply(EditCommand::SetSpeed {
            clips: vec![v1],
            speed: 5_000,
            reverse: false,
            maintain_pitch: false,
            ripple: false,
            duration: None,
        })
    };
    assert_eq!(set_speed(&mut p), Err(EditError::Remapped));
    // 속도를 바꾼 클립에는 시간 다시 매기기를 쓸 수 없다.
    let right = p.sequence().unwrap().video_tracks()[0].clips()[1].id;
    p.apply(EditCommand::SetSpeed {
        clips: vec![right],
        speed: 5_000,
        reverse: false,
        maintain_pitch: false,
        ripple: false,
        duration: None,
    })
    .unwrap();
    assert_eq!(
        p.apply(EditCommand::ToggleRemap {
            clip: right,
            at: SeqFrame(200)
        }),
        Err(EditError::NotRemappable)
    );
}

#[test]
fn remapping_is_saved_and_a_damaged_one_is_caught() {
    let (mut p, v1) = project();
    p.apply(EditCommand::ToggleRemap {
        clip: v1,
        at: SeqFrame(60),
    })
    .unwrap();
    speed(&mut p, v1, 100, 250).unwrap();
    let text = p.to_json();
    let back = Project::from_json(&text).unwrap();
    assert_eq!(clip(&back, v1).remap, clip(&p, v1).remap);
    assert_eq!(clip(&back, v1).frames, clip(&p, v1).frames);
    let broken = text.replace("\"speed\": 25000", "\"speed\": 0");
    assert_ne!(broken, text);
    assert!(matches!(Project::from_json(&broken), Err(ProjectFileError::Damaged(_))));
}

#[test]
fn effect_keyframes_on_a_remapped_clip_move_by_sequence_frames() {
    use katarina_core::Property;
    use katarina_core::keyframe_edit::{KeyRef, KeyTarget};
    let (mut p, v1) = project();
    p.apply(EditCommand::ToggleRemap {
        clip: v1,
        at: SeqFrame(30),
    })
    .unwrap();
    speed(&mut p, v1, 40, 300).unwrap();
    // 비율 키프레임을 40과 60에 두고(빠른 구간) 10프레임 뒤로 옮긴다.
    p.apply(EditCommand::ToggleAnimation {
        clip: v1,
        property: Property::Scale,
        at: SeqFrame(40),
    })
    .unwrap();
    p.apply(EditCommand::ToggleKeyframe {
        clip: v1,
        property: Property::Scale,
        at: SeqFrame(60),
    })
    .unwrap();
    let keys = |p: &Project| -> Vec<i64> {
        let c = clip(p, v1);
        c.keyframes.scale.iter().map(|k| c.key_frame(k.at, rate()).0).collect()
    };
    assert_eq!(keys(&p), [40, 60]);
    let refs: Vec<KeyRef> = clip(&p, v1)
        .keyframes
        .scale
        .iter()
        .map(|k| KeyRef {
            clip: v1,
            target: KeyTarget::Intrinsic(Property::Scale),
            at: k.at,
        })
        .collect();
    p.apply(EditCommand::MoveKeyframes { keys: refs, delta: 10 }).unwrap();
    assert_eq!(keys(&p), [50, 70]);
}

#[test]
fn a_key_between_frames_is_found_where_it_shows() {
    let (mut p, v1) = project();
    p.apply(EditCommand::ToggleRemap {
        clip: v1,
        at: SeqFrame(60),
    })
    .unwrap();
    // 앞 구간 70%: 원본 60프레임은 85.71프레임에 보이고, 86에 표시된다.
    speed(&mut p, v1, 0, 70).unwrap();
    let shown = clip(&p, v1).key_frame(frames(60), rate());
    assert_eq!(shown, SeqFrame(86));
    assert_eq!(clip(&p, v1).remap_key_at(shown, rate()), Some(0));
    // 그 자리에서 속도 전환을 주고, 키프레임을 뺀다(새 키프레임을 만들지 않는다).
    p.apply(EditCommand::SetRemapRamp {
        clip: v1,
        at: shown,
        ramp: 6,
    })
    .unwrap();
    assert_eq!(clip(&p, v1).remap.unwrap().keys[0].ramp, 6);
    p.apply(EditCommand::ToggleRemapKey { clip: v1, at: shown }).unwrap();
    assert!(clip(&p, v1).remap.unwrap().keys.is_empty());
}

#[test]
fn extending_the_head_reads_the_earlier_segment_at_its_own_speed() {
    let (mut p, v1) = project();
    p.apply(EditCommand::ToggleRemap {
        clip: v1,
        at: SeqFrame(60),
    })
    .unwrap();
    // 원본 60프레임까지 100%, 그 뒤 200%. 원본 100프레임부터 보이는 조각(잘라 낸 오른쪽)을 머리로 30프레임 늘리면,
    // 20프레임은 200%로 원본 60까지, 남은 10프레임은 100%로 원본 50까지 간다.
    speed(&mut p, v1, 100, 200).unwrap();
    let mut right = clip(&p, v1);
    right.source_in = frames(100);
    assert_eq!(right.source_in_after_start_move(-30, rate()), frames(50));
    assert_eq!(right.source_in_after_start_move(-10, rate()), frames(80));
    // 앞으로 줄이면 그대로 원본을 따라간다.
    assert_eq!(right.source_in_after_start_move(10, rate()), frames(120));
}

#[test]
fn a_dragged_key_shows_at_the_frame_it_is_moved_to() {
    let (mut p, v1) = project();
    p.apply(EditCommand::ToggleRemap {
        clip: v1,
        at: SeqFrame(60),
    })
    .unwrap();
    speed(&mut p, v1, 100, 200).unwrap();
    assert_eq!(clip(&p, v1).frames, 180);
    let move_key = |p: &mut Project, key: usize, to: i64| {
        p.apply(EditCommand::MoveRemapKey {
            clip: v1,
            key,
            to: SeqFrame(to),
        })
    };
    let key_at = |p: &Project, key: usize| clip(p, v1).remap.unwrap().keys[key].at;

    // 뒤로 30프레임: 앞 구간(100%)이 90프레임이 되고, 남은 원본 210프레임은 200%로 105프레임.
    move_key(&mut p, 0, 90).unwrap();
    assert_eq!(p.history().last().unwrap().label, "키프레임 이동");
    assert_eq!(key_at(&p, 0), frames(90));
    assert_eq!(clip(&p, v1).frames, 195);
    assert_eq!(clip(&p, v1).source_out(rate()), frames(300));
    // 앞으로: 그 프레임에 보이던 원본에 붙는다.
    move_key(&mut p, 0, 30).unwrap();
    assert_eq!(key_at(&p, 0), frames(30));
    assert_eq!(clip(&p, v1).frames, 165);
    // 같은 자리면 바뀌지 않는다. 없는 키프레임은 옮길 수 없다.
    assert_eq!(move_key(&mut p, 0, 30), Err(EditError::Unchanged));
    assert_eq!(move_key(&mut p, 3, 30), Err(EditError::NoKeyframe));

    // 속도 전환이 있어도 옮긴 프레임에 보이고, 전환은 거기서 시작한다.
    p.apply(EditCommand::SetRemapRamp {
        clip: v1,
        at: SeqFrame(30),
        ramp: 12,
    })
    .unwrap();
    move_key(&mut p, 0, 50).unwrap();
    let c = clip(&p, v1);
    assert_eq!(c.key_frame(key_at(&p, 0), rate()), SeqFrame(50));
    let remap = c.remap.as_ref().unwrap();
    assert_eq!(remap.key_spans(c.source_in, rate()), [(50.0, 50.0, 62.0)]);
    // 그 자리의 속도: 앞 100%, 전환 가운데 150%, 뒤 200%.
    let speed_at = |t: f64| remap.speed_at(c.source_in, t, rate()).round();
    assert_eq!(
        (speed_at(10.0), speed_at(56.0), speed_at(70.0)),
        (10_000.0, 15_000.0, 20_000.0)
    );

    // 이웃 키프레임은 넘지 않는다: 프레임 100(원본 144)에 키프레임을 하나 더 두고 첫 것을 그 뒤로 끈다.
    p.apply(EditCommand::ToggleRemapKey {
        clip: v1,
        at: SeqFrame(100),
    })
    .unwrap();
    assert_eq!(key_at(&p, 1), frames(144));
    move_key(&mut p, 0, 170).unwrap();
    assert_eq!(key_at(&p, 0), Tick(frames(144).0 - 1));
    move_key(&mut p, 1, 0).unwrap_err();
    assert!(clip(&p, v1).remap.unwrap().is_valid());
}

/// 키프레임 하나(원본 60프레임)에 `change`를 한 프로젝트.
fn paused(change: katarina_core::RemapKeyChange) -> (Project, ClipId) {
    let (mut p, v1) = project();
    p.apply(EditCommand::ToggleRemap {
        clip: v1,
        at: SeqFrame(60),
    })
    .unwrap();
    p.apply(EditCommand::SetRemapKey {
        clip: v1,
        key: 0,
        change,
    })
    .unwrap();
    (p, v1)
}

/// 클립의 프레임마다 보이는 원본 프레임(가장 가까운 것).
fn shown(c: &katarina_core::Clip) -> Vec<i64> {
    (0..c.frames)
        .map(|t| {
            let s = c.source_at(SeqFrame(c.start.0 + t), rate());
            (s.0 as f64 / frames(1).0 as f64).round() as i64
        })
        .collect()
}

#[test]
fn a_key_holds_its_frame_and_the_clip_grows_by_the_hold() {
    use katarina_core::RemapKeyChange::{Hold, Reverse};
    let (mut p, v1) = paused(Hold(30));
    assert_eq!(p.history().last().unwrap().label, "정지 구간");
    let c = clip(&p, v1);
    // 60프레임까지 그대로, 30프레임 동안 그 장, 그 뒤 이어서: 원본 끝은 그대로다.
    assert_eq!(c.frames, 330);
    let frames_shown = shown(&c);
    assert_eq!(frames_shown[58..62], [58, 59, 60, 60]);
    assert!(frames_shown[60..90].iter().all(|f| *f == 60));
    assert_eq!(frames_shown[90..93], [60, 61, 62]);
    assert_eq!(c.source_out(rate()), frames(300));
    // 키프레임은 멈추기 시작하는 프레임에 보이고, 정지 구간에서는 속도가 0이다.
    let remap = c.remap.as_ref().unwrap();
    assert_eq!(c.key_frame(remap.keys[0].at, rate()), SeqFrame(60));
    assert_eq!(remap.key_spans(c.source_in, rate()), [(60.0, 90.0, 90.0)]);
    assert_eq!(remap.speed_at(c.source_in, 75.0, rate()), 0.0);

    // 렌더 조각: 정지 구간은 그 장을 고정해 읽는다.
    let runs = remap.runs(c.source_in, c.frames, rate());
    let held: Vec<_> = runs.iter().filter(|r| r.hold).collect();
    assert_eq!(held.len(), 1);
    assert_eq!((held[0].from, held[0].to, held[0].source), (60, 90, frames(60)));
    let timing = katarina_core::Timing::at(&c, SeqFrame(70), rate()).unwrap();
    assert_eq!(timing.pace.hold, Some(frames(60)));

    // 정지 구간 안에는 키프레임을 둘 수 없다. 거꾸로 재생으로 바꾸면 정지 구간은 없어진다.
    assert_eq!(
        p.apply(EditCommand::ToggleRemapKey {
            clip: v1,
            at: SeqFrame(75)
        }),
        Err(EditError::Unchanged)
    );
    p.apply(EditCommand::SetRemapKey {
        clip: v1,
        key: 0,
        change: Reverse(10),
    })
    .unwrap();
    let k = clip(&p, v1).remap.unwrap().keys[0];
    assert_eq!((k.hold, k.reverse), (0, 10));
    // 0으로 하면 없어지고 길이도 돌아온다.
    p.apply(EditCommand::SetRemapKey {
        clip: v1,
        key: 0,
        change: Reverse(0),
    })
    .unwrap();
    assert_eq!(clip(&p, v1).frames, 300);
}

#[test]
fn a_key_plays_backwards_and_comes_back() {
    use katarina_core::RemapKeyChange::Reverse;
    let (mut p, v1) = paused(Reverse(20));
    assert_eq!(p.history().last().unwrap().label, "거꾸로 재생");
    let c = clip(&p, v1);
    // 20프레임 되돌아갔다가 20프레임 다시 온다.
    assert_eq!(c.frames, 340);
    let frames_shown = shown(&c);
    assert_eq!(frames_shown[59..63], [59, 60, 59, 58]);
    assert_eq!(frames_shown[79..83], [41, 40, 41, 42]);
    assert_eq!(frames_shown[99..103], [59, 60, 61, 62]);
    assert_eq!(c.source_out(rate()), frames(300));
    let remap = c.remap.as_ref().unwrap();
    assert_eq!(remap.key_spans(c.source_in, rate()), [(60.0, 100.0, 100.0)]);
    assert_eq!(remap.speed_at(c.source_in, 70.0, rate()), 10_000.0);

    // 렌더 조각: 되돌아가는 조각은 거꾸로 읽고, 조각의 시간으로 읽은 원본이 클립과 같다.
    let runs = remap.runs(c.source_in, c.frames, rate());
    assert!(runs.windows(2).all(|w| w[0].to == w[1].from));
    let back: Vec<_> = runs.iter().filter(|r| r.reverse).collect();
    assert_eq!(back.len(), 1);
    assert_eq!((back[0].from, back[0].to, back[0].source), (60, 80, frames(60)));
    for t in [0, 30, 60, 61, 79, 80, 81, 99, 100, 200] {
        let timing = katarina_core::Timing::at(&c, SeqFrame(t), rate()).unwrap();
        assert_eq!(timing.pace.reverse, (60..80).contains(&t), "frame {t}");
        assert_eq!(
            timing.source_at(t, rate()),
            c.source_at(SeqFrame(t), rate()),
            "frame {t}"
        );
    }

    // 원본의 처음과 앞 키프레임은 넘지 않는다.
    let reverse = |p: &mut Project, key: usize, n: i64| {
        p.apply(EditCommand::SetRemapKey {
            clip: v1,
            key,
            change: Reverse(n),
        })
        .unwrap();
        clip(p, v1).remap.unwrap().keys[key].reverse
    };
    assert_eq!(reverse(&mut p, 0, 500), 60);
    assert_eq!(reverse(&mut p, 0, 0), 0);
    p.apply(EditCommand::ToggleRemapKey {
        clip: v1,
        at: SeqFrame(30),
    })
    .unwrap();
    assert_eq!(reverse(&mut p, 1, 500), 29);
    assert!(clip(&p, v1).remap.unwrap().is_valid());
}

#[test]
fn a_curved_ramp_starts_and_ends_slowly_over_the_same_source() {
    use katarina_core::RemapKeyChange::Ease;
    let (mut p, v1) = project();
    p.apply(EditCommand::ToggleRemap {
        clip: v1,
        at: SeqFrame(30),
    })
    .unwrap();
    speed(&mut p, v1, 40, 300).unwrap();
    p.apply(EditCommand::SetRemapRamp {
        clip: v1,
        at: SeqFrame(30),
        ramp: 12,
    })
    .unwrap();
    let straight = clip(&p, v1);
    p.apply(EditCommand::SetRemapKey {
        clip: v1,
        key: 0,
        change: Ease(100),
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "속도 전환 곡선");
    let c = clip(&p, v1);
    // 전환이 지나는 원본과 클립 길이는 곧은 전환과 같다.
    assert_eq!(c.frames, straight.frames);
    assert_eq!(source_frame(&p, v1, 42), 54.0);
    // 가운데는 같고(200%), 처음 1/4은 곧은 전환(150%)보다 느리고 끝 1/4은(250%) 빠르다.
    let remap = c.remap.as_ref().unwrap();
    let speed_at = |t: f64| remap.speed_at(c.source_in, t, rate()) / 100.0;
    assert!((speed_at(36.0) - 200.0).abs() < 0.01, "{}", speed_at(36.0));
    assert!((speed_at(33.0) - 131.25).abs() < 0.01, "{}", speed_at(33.0));
    assert!((speed_at(39.0) - 268.75).abs() < 0.01, "{}", speed_at(39.0));
    let line = remap.speed_line(c.source_in, c.frames, rate());
    assert!(line.windows(2).all(|w| w[1].0 >= w[0].0 && w[1].1 >= w[0].1 - 1e-6));
    // 렌더 조각으로 읽은 원본이 클립과 반 프레임 안에서 맞는다.
    let runs = remap.runs(c.source_in, c.frames, rate());
    for r in &runs {
        for t in r.from..r.to {
            let read = r.source.0 as f64 + (t - r.from) as f64 * frames(1).0 as f64 * f64::from(r.speed) / 10_000.0;
            let exact = source_frame(&p, v1, t) * frames(1).0 as f64;
            assert!((read - exact).abs() < frames(1).0 as f64 / 2.0, "frame {t}");
        }
    }
}

#[test]
fn cutting_or_trimming_inside_a_pause_keeps_every_frame_where_it_was() {
    use katarina_core::RemapKeyChange::{Hold, Reverse};
    for change in [Hold(30), Reverse(20)] {
        let (p, v1) = paused(change);
        let whole = shown(&clip(&p, v1));
        // 정지 구간·거꾸로 재생의 앞, 처음, 안(되돌아가는 중·다시 오는 중), 끝, 뒤에서 자른다.
        for at in [30, 60, 61, 70, 80, 85, 89, 90, 99, 100, 101, 150] {
            let mut cut = p.clone();
            cut.apply(EditCommand::Razor {
                clip: v1,
                at: SeqFrame(at),
            })
            .unwrap();
            let pieces = cut.sequence().unwrap().video_tracks()[0].clips().to_vec();
            assert_eq!(pieces.len(), 2);
            let both: Vec<i64> = pieces.iter().flat_map(shown).collect();
            assert_eq!(both, whole, "{change:?} cut at {at}");
            assert!(pieces.iter().all(|c| c.remap.as_ref().unwrap().is_valid()));
        }
    }
}

#[test]
fn a_pause_trimmed_off_the_head_does_not_come_back() {
    use katarina_core::RemapKeyChange::Hold;
    let (p, v1) = paused(Hold(30));
    let c = clip(&p, v1);
    let whole = shown(&c);
    // 머리를 정지 구간 뒤(프레임 120)까지 줄였다가 다시 50프레임 늘린다: 뒤의 장들은 제자리에 있고, 늘린 곳은
    // 정지 구간 없이 그 앞의 원본이다.
    let mut cut = c.clone();
    (cut.source_in, cut.remap) = (
        c.source_in_after_start_move(120, rate()),
        c.remap_after_start_move(120, rate()),
    );
    (cut.start, cut.frames) = (SeqFrame(120), c.frames - 120);
    assert_eq!(shown(&cut), whole[120..]);
    let mut grown = cut.clone();
    (grown.source_in, grown.remap) = (
        cut.source_in_after_start_move(-50, rate()),
        cut.remap_after_start_move(-50, rate()),
    );
    (grown.start, grown.frames) = (SeqFrame(70), cut.frames + 50);
    let again = shown(&grown);
    assert_eq!(again[50..], whole[120..]);
    assert_eq!(again[..3], [40, 41, 42]);
}

#[test]
fn pauses_and_curves_are_saved_and_a_key_with_both_pauses_is_caught() {
    use katarina_core::RemapKeyChange::{Ease, Hold};
    let (mut p, v1) = paused(Hold(30));
    speed(&mut p, v1, 200, 200).unwrap();
    p.apply(EditCommand::SetRemapRamp {
        clip: v1,
        at: SeqFrame(60),
        ramp: 10,
    })
    .unwrap();
    p.apply(EditCommand::SetRemapKey {
        clip: v1,
        key: 0,
        change: Ease(40),
    })
    .unwrap();
    let text = p.to_json();
    let back = Project::from_json(&text).unwrap();
    assert_eq!(clip(&back, v1).remap, clip(&p, v1).remap);
    let k = clip(&back, v1).remap.unwrap().keys[0];
    assert_eq!((k.hold, k.ease, k.ramp), (30, 40, 10));
    let broken = text.replace("\"hold\": 30", "\"hold\": 30,\n \"reverse\": 5");
    assert_ne!(broken, text);
    assert!(matches!(Project::from_json(&broken), Err(ProjectFileError::Damaged(_))));
}
