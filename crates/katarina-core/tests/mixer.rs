//! 트랙 믹서: 트랙 볼륨·팬·음소거, 믹스 볼륨, 트랙 유형, 자동화 모드, 트랙 키프레임과 렌더 계획의 믹서 줄.
//! FilmCraft의 테스트(`crates/engine/src/mixer_tests.rs`, `crates/render/src/mixer_tests.rs`)를 옮겨 왔다.

use std::path::PathBuf;

use katarina_core::{
    AudioStreamInfo, AutomationMode, EditCommand, EditError, FrameRate, Lane, LaneKey, MediaInfo, MediaKind, Project,
    SeqFrame, Strip, Tick, TrackChange, TrackChannels, TrackId, VideoStreamInfo, lane_value_at,
};

fn fps30() -> FrameRate {
    FrameRate::new(30, 1).unwrap()
}

/// 12초짜리 영상(소리 있음).
fn media(name: &str) -> MediaInfo {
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
    }
}

fn project() -> Project {
    let mut p = Project::new();
    p.load_media(media("바다"));
    p
}

fn a(p: &Project, n: usize) -> TrackId {
    p.sequence().unwrap().audio_tracks()[n].id
}

fn sec(s: i64) -> Tick {
    Tick(s * katarina_core::TICKS_PER_SECOND as i64)
}

fn set(p: &mut Project, strip: Strip, lane: Lane, value: i32, at: Tick) -> Result<(), EditError> {
    p.apply(EditCommand::SetStripValue { strip, lane, value, at })
}

fn add(p: &mut Project, strip: Strip, lane: Lane, at: Tick, value: i32) -> Result<(), EditError> {
    p.apply(EditCommand::AddTrackKeyframe { strip, lane, at, value })
}

fn keys(p: &Project, strip: Strip, lane: Lane) -> Vec<(i64, i32)> {
    p.sequence()
        .unwrap()
        .strip_keys(strip, lane)
        .iter()
        .map(|k| (k.at.0, k.value))
        .collect()
}

fn label(p: &Project) -> &'static str {
    p.history().last().unwrap().label
}

#[test]
fn lane_values_are_linear_between_keyframes_and_hold_for_mute() {
    let k = |at: i64, value: i32| LaneKey { at: Tick(at), value };
    let keys = [k(10, 0), k(20, -200), k(30, -200)];
    assert_eq!(lane_value_at(&[], Tick(5), false), None);
    // 첫 키프레임 앞은 첫 값, 마지막 뒤는 마지막 값, 사이는 선형.
    assert_eq!(lane_value_at(&keys, Tick(0), false), Some(0.0));
    assert_eq!(lane_value_at(&keys, Tick(15), false), Some(-100.0));
    assert_eq!(lane_value_at(&keys, Tick(99), false), Some(-200.0));
    // 홀드는 다음 키프레임까지 앞 값.
    let mute = [k(0, 0), k(10, 1), k(20, 0)];
    assert_eq!(lane_value_at(&mute, Tick(9), true), Some(0.0));
    assert_eq!(lane_value_at(&mute, Tick(10), true), Some(1.0));
    assert_eq!(lane_value_at(&mute, Tick(19), true), Some(1.0));
    assert_eq!(lane_value_at(&mute, Tick(20), true), Some(0.0));
}

#[test]
fn mixer_controls_set_static_values_or_keyframes_like_filmcraft() {
    // FilmCraft `set_value`: 키프레임이 있고 자동화를 읽으면 그 자리의 키프레임, 아니면 고정 값.
    let mut p = project();
    let a1 = Strip::Track(a(&p, 0));
    set(&mut p, a1, Lane::Volume, -60, sec(1)).unwrap();
    assert_eq!(label(&p), "트랙 믹서 조정");
    let track = |p: &Project| p.sequence().unwrap().audio_tracks()[0].clone();
    assert_eq!(track(&p).volume, -60);
    // 범위로 맞추고, 그대로면 작업 내역에 남지 않는다.
    set(&mut p, a1, Lane::Volume, 999, sec(1)).unwrap();
    assert_eq!(track(&p).volume, 150);
    assert_eq!(set(&mut p, a1, Lane::Volume, 150, sec(1)), Err(EditError::Unchanged));
    set(&mut p, a1, Lane::Pan, -2000, sec(1)).unwrap();
    assert_eq!(track(&p).pan, -1000);
    set(&mut p, a1, Lane::Mute, 1, sec(1)).unwrap();
    assert!(track(&p).muted);
    // 키프레임이 생기면 값은 그 자리의 키프레임이 된다(고정 값은 그대로).
    add(&mut p, a1, Lane::Volume, sec(0), -100).unwrap();
    assert_eq!(label(&p), "트랙 키프레임 추가");
    set(&mut p, a1, Lane::Volume, -300, sec(2)).unwrap();
    assert_eq!(keys(&p, a1, Lane::Volume), [(0, -100), (sec(2).0, -300)]);
    assert_eq!(track(&p).volume, 150);
    let seq = p.sequence().unwrap();
    assert_eq!(seq.strip_value(a1, Lane::Volume, sec(1)), Some(-200.0));
    // 끔이면 키프레임을 읽지 않으므로 고정 값을 바꾼다.
    p.apply(EditCommand::SetAutomation {
        strip: a1,
        mode: AutomationMode::Off,
    })
    .unwrap();
    assert_eq!(label(&p), "트랙 믹서 설정");
    set(&mut p, a1, Lane::Volume, -10, sec(1)).unwrap();
    assert_eq!(track(&p).volume, -10);
    assert_eq!(keys(&p, a1, Lane::Volume).len(), 2);
    assert_eq!(p.sequence().unwrap().strip_value(a1, Lane::Volume, sec(2)), Some(-10.0));
    // 믹스는 볼륨만 있다.
    set(&mut p, Strip::Mix, Lane::Volume, -30, sec(0)).unwrap();
    assert_eq!(p.sequence().unwrap().mix().volume, -30);
    assert_eq!(
        set(&mut p, Strip::Mix, Lane::Pan, 10, sec(0)),
        Err(EditError::NoSuchTrack)
    );
    // 비디오 트랙에는 믹서가 없다.
    let v1 = p.sequence().unwrap().video_tracks()[0].id;
    assert_eq!(
        set(&mut p, Strip::Track(v1), Lane::Volume, -10, sec(0)),
        Err(EditError::NoSuchTrack)
    );
}

#[test]
fn track_keyframes_are_added_moved_between_neighbours_and_deleted() {
    let mut p = project();
    let a1 = Strip::Track(a(&p, 0));
    for (s, v) in [(1, 0), (2, -200), (3, 0)] {
        add(&mut p, a1, Lane::Volume, sec(s), v).unwrap();
    }
    // 같은 자리면 값을 바꾼다.
    add(&mut p, a1, Lane::Volume, sec(3), 50).unwrap();
    assert_eq!(keys(&p, a1, Lane::Volume).len(), 3);
    assert_eq!(add(&mut p, a1, Lane::Volume, Tick(-1), 0), Err(EditError::BeforeStart));
    // 옮기면 이웃 사이(한 틱 떨어진 곳)로 맞춘다.
    let mv = |p: &mut Project, at: Tick, to: Tick, value: i32| {
        p.apply(EditCommand::MoveTrackKeyframe {
            strip: a1,
            lane: Lane::Volume,
            at,
            to,
            value,
        })
    };
    mv(&mut p, sec(2), sec(9), -300).unwrap();
    assert_eq!(label(&p), "트랙 키프레임 이동");
    assert_eq!(
        keys(&p, a1, Lane::Volume),
        [(sec(1).0, 0), (sec(3).0 - 1, -300), (sec(3).0, 50)]
    );
    mv(&mut p, sec(1), Tick(-50), -2000).unwrap();
    assert_eq!(keys(&p, a1, Lane::Volume)[0], (0, -960));
    assert_eq!(mv(&mut p, Tick(0), Tick(0), -960), Err(EditError::Unchanged));
    assert_eq!(mv(&mut p, sec(7), sec(8), 0), Err(EditError::NoKeyframe));
    // 지우기. 모두 지우면 고정 값이 다시 들린다.
    for at in [Tick(0), Tick(sec(3).0 - 1), sec(3)] {
        p.apply(EditCommand::DeleteTrackKeyframe {
            strip: a1,
            lane: Lane::Volume,
            at,
        })
        .unwrap();
    }
    assert_eq!(label(&p), "트랙 키프레임 삭제");
    assert_eq!(p.sequence().unwrap().strip_value(a1, Lane::Volume, sec(1)), Some(0.0));
    // 되돌리기는 한 단계씩.
    p.undo();
    assert_eq!(keys(&p, a1, Lane::Volume).len(), 1);
}

#[test]
fn track_types_record_arm_and_new_tracks() {
    let mut p = project();
    let id = a(&p, 1);
    p.apply(EditCommand::Track {
        track: id,
        change: TrackChange::Channels(TrackChannels::Mono),
    })
    .unwrap();
    assert_eq!(label(&p), "트랙 믹서 설정");
    p.apply(EditCommand::Track {
        track: id,
        change: TrackChange::RecordArm(true),
    })
    .unwrap();
    let track = p.sequence().unwrap().track(id).unwrap().clone();
    assert_eq!((track.channels, track.record_arm), (TrackChannels::Mono, true));
    // 트랙 추가는 트랙 유형을 고른다.
    p.apply(EditCommand::AddTracks {
        video: 0,
        video_after: 0,
        audio: 2,
        audio_after: 3,
        audio_channels: TrackChannels::Adaptive,
    })
    .unwrap();
    let types: Vec<TrackChannels> = p
        .sequence()
        .unwrap()
        .audio_tracks()
        .iter()
        .map(|t| t.channels)
        .collect();
    assert_eq!(
        types,
        [
            TrackChannels::Stereo,
            TrackChannels::Mono,
            TrackChannels::Stereo,
            TrackChannels::Adaptive,
            TrackChannels::Adaptive
        ]
    );
    // 비디오 트랙에는 없다.
    let v1 = p.sequence().unwrap().video_tracks()[0].id;
    assert_eq!(
        p.apply(EditCommand::Track {
            track: v1,
            change: TrackChange::RecordArm(true),
        }),
        Err(EditError::NoSuchTrack)
    );
}

#[test]
fn the_mixer_is_saved_only_when_changed_and_reopens() {
    let mut p = project();
    let json = p.to_json();
    for field in [
        "\"volume\"",
        "\"pan\"",
        "\"lanes\"",
        "\"automation\"",
        "\"mix\"",
        "\"record_arm\"",
    ] {
        assert!(!json.contains(field), "{field}");
    }
    let a1 = Strip::Track(a(&p, 0));
    set(&mut p, a1, Lane::Pan, 250, sec(0)).unwrap();
    add(&mut p, a1, Lane::Mute, sec(1), 1).unwrap();
    set(&mut p, Strip::Mix, Lane::Volume, -45, sec(0)).unwrap();
    let reopened = Project::from_json(&p.to_json()).unwrap();
    let seq = reopened.sequence().unwrap();
    assert_eq!(seq.audio_tracks()[0].pan, 250);
    assert_eq!(seq.audio_tracks()[0].lanes.mute, [LaneKey { at: sec(1), value: 1 }]);
    assert_eq!(seq.mix().volume, -45);
}

#[test]
fn render_plans_carry_each_tracks_mixer_and_the_mix_fader() {
    let mut p = project();
    let a1 = Strip::Track(a(&p, 0));
    p.apply(EditCommand::Track {
        track: a(&p, 0),
        change: TrackChange::Channels(TrackChannels::Mono),
    })
    .unwrap();
    set(&mut p, a1, Lane::Volume, -60, sec(0)).unwrap();
    add(&mut p, a1, Lane::Pan, sec(1), 500).unwrap();
    add(&mut p, Strip::Mix, Lane::Volume, sec(2), -100).unwrap();
    let plan = p.render_plan().unwrap();
    let strip = &plan.audio[0].strip;
    assert!(strip.mono);
    assert_eq!((strip.volume, strip.pan), (-60, 0));
    assert_eq!(strip.pan_keys, [LaneKey { at: sec(1), value: 500 }]);
    assert!(strip.volume_keys.is_empty() && strip.mute_keys.is_empty());
    assert_eq!(
        plan.mix.volume_keys,
        [LaneKey {
            at: sec(2),
            value: -100
        }]
    );
    // 가운데부터 재생하거나 구간을 자르면 키프레임 시각이 그 자리부터 잰 값이 된다.
    let tail = plan.audio_tail_from(SeqFrame(15));
    assert_eq!(tail[0].strip.pan_keys[0].at, Tick(sec(1).0 / 2));
    assert_eq!(plan.mix_from(SeqFrame(30)).volume_keys[0].at, sec(1));
    let part = plan.slice(SeqFrame(30), SeqFrame(90));
    assert_eq!(part.audio[0].strip.pan_keys[0].at, Tick(0));
    assert_eq!(part.mix.volume_keys[0].at, sec(1));
    // 끔이면 키프레임을 계획에 넣지 않는다.
    p.apply(EditCommand::SetAutomation {
        strip: a1,
        mode: AutomationMode::Off,
    })
    .unwrap();
    assert!(p.render_plan().unwrap().audio[0].strip.pan_keys.is_empty());
}

#[test]
fn soloed_but_muted_tracks_are_silent_and_mute_keyframes_override_the_switch() {
    // FilmCraft `solo_and_mute_logic`: 솔로여도 음소거면 들리지 않는다.
    let mut p = project();
    let id = a(&p, 0);
    for change in [TrackChange::Solo(true), TrackChange::Mute(true)] {
        p.apply(EditCommand::Track { track: id, change }).unwrap();
    }
    assert!(p.render_plan().unwrap().audio.is_empty());
    // 음소거 키프레임을 읽으면 고정 음소거는 무시하고 키프레임이 정한다.
    add(&mut p, Strip::Track(id), Lane::Mute, sec(0), 0).unwrap();
    let plan = p.render_plan().unwrap();
    assert_eq!(plan.audio.len(), 1);
    assert_eq!(plan.audio[0].strip.mute_keys.len(), 1);
}

#[test]
fn submixes_collect_tracks_and_carry_their_mixer_into_the_plan() {
    let mut p = project();
    let a1 = a(&p, 0);
    assert!(!p.to_json().contains("submixes"));
    p.apply(EditCommand::AddSubmix {
        channels: TrackChannels::Stereo,
    })
    .unwrap();
    assert_eq!(label(&p), "오디오 서브믹스 트랙 추가");
    p.apply(EditCommand::AddSubmix {
        channels: TrackChannels::Mono,
    })
    .unwrap();
    let seq = p.sequence().unwrap();
    let (s1, s2) = (seq.submix_tracks()[0].id, seq.submix_tracks()[1].id);
    assert_eq!(seq.submix_tracks()[1].name, "서브믹스 2");
    assert_eq!(seq.audio_tracks().len(), 3, "not a timeline track");
    assert!(seq.track(s1).is_some());

    // A1 → 서브믹스 1 → 서브믹스 2 → 믹스. 서브믹스는 그 뒤의 서브믹스로만 보낸다.
    let output = |p: &mut Project, track, output| p.apply(EditCommand::SetOutput { track, output });
    output(&mut p, a1, Some(s1)).unwrap();
    assert_eq!(label(&p), "트랙 믹서 설정");
    output(&mut p, s1, Some(s2)).unwrap();
    assert_eq!(output(&mut p, s2, Some(s1)), Err(EditError::NoSuchTrack), "no feedback");
    assert_eq!(output(&mut p, s1, Some(s1)), Err(EditError::NoSuchTrack));
    assert_eq!(output(&mut p, a1, Some(s1)), Err(EditError::Unchanged));
    set(&mut p, Strip::Track(s1), Lane::Volume, -60, sec(0)).unwrap();
    add(&mut p, Strip::Track(s2), Lane::Pan, sec(1), 300).unwrap();
    let plan = p.render_plan().unwrap();
    let route = &plan.audio[0].route;
    assert_eq!(route.len(), 2);
    assert_eq!(route[0].volume, -60);
    assert!(route[1].mono);
    assert_eq!(route[1].pan_keys, [LaneKey { at: sec(1), value: 300 }]);
    assert_eq!(
        plan.audio_tail_from(SeqFrame(15))[0].route[1].pan_keys[0].at,
        Tick(sec(1).0 / 2)
    );
    assert_eq!(
        plan.slice(SeqFrame(30), SeqFrame(90)).audio[0].route[1].pan_keys[0].at,
        Tick(0)
    );

    // 지나는 서브믹스를 음소거하면 들리지 않는다. 다른 서브믹스를 솔로로 하면 들리지 않고, 지나는 서브믹스를 솔로로
    // 하면 들린다.
    let track = |p: &mut Project, track, change| p.apply(EditCommand::Track { track, change });
    track(&mut p, s2, TrackChange::Mute(true)).unwrap();
    assert!(p.render_plan().unwrap().audio.is_empty());
    p.undo();
    p.apply(EditCommand::AddSubmix {
        channels: TrackChannels::Stereo,
    })
    .unwrap();
    let s3 = p.sequence().unwrap().submix_tracks()[2].id;
    track(&mut p, s3, TrackChange::Solo(true)).unwrap();
    assert!(p.render_plan().unwrap().audio.is_empty());
    track(&mut p, s1, TrackChange::Solo(true)).unwrap();
    assert_eq!(p.render_plan().unwrap().audio.len(), 1);

    // 저장하고 다시 열어도, 시퀀스를 복제해도 같은 길로 간다(사본은 제 서브믹스로).
    let reopened = Project::from_json(&p.to_json()).unwrap();
    let seq = reopened.sequence().unwrap();
    assert_eq!(seq.audio_tracks()[0].output, Some(s1));
    assert_eq!(seq.route(&seq.audio_tracks()[0]).len(), 2);
    let original = p.sequence().unwrap().id();
    p.apply(EditCommand::DuplicateItems { items: vec![original] }).unwrap();
    let copy = p.sequences().find(|s| s.id() != original).unwrap();
    let route: Vec<TrackId> = copy.route(&copy.audio_tracks()[0]).iter().map(|t| t.id).collect();
    assert_eq!(route.len(), 2);
    assert_eq!(route[0], copy.submix_tracks()[0].id);
    assert!(!route.contains(&s1) && !route.contains(&s2));

    // 서브믹스를 지우면 그리로 보내던 줄은 믹스로 간다.
    p.apply(EditCommand::DeleteSubmix { track: s1 }).unwrap();
    assert_eq!(label(&p), "서브믹스 트랙 삭제");
    let seq = p.sequence_by_id(original).unwrap();
    assert_eq!(seq.audio_tracks()[0].output, None);
    assert_eq!(seq.submix_tracks().len(), 2);
}
