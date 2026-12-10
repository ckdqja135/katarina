//! 채널 맵: 클립 수정 ▸ 오디오 채널(프로젝트 항목의 맵과 타임라인 클립의 원본 채널), 여러 오디오 클립으로 놓기,
//! 모노로 분리. FilmCraft의 테스트(`crates/engine/src/audio_placement_tests.rs`, `clip_ops_tests.rs`)를 옮겨 왔다.

use std::path::PathBuf;

use katarina_core::{
    AssetId, AudioChannels, AudioStreamInfo, ChannelMap, ClipId, EditCommand, EditError, FrameRate, MediaInfo,
    MediaKind, PICKED_SOURCE, PlaceTrack, Project, SeqFrame, Tick, VideoStreamInfo,
};

fn fps30() -> FrameRate {
    FrameRate::new(30, 1).unwrap()
}

/// 12초짜리 영상(소리 `channels`채널).
fn media(name: &str, channels: u16) -> MediaInfo {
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
            channels,
        }),
        notices: Vec::new(),
        timecode: None,
        synthetic: None,
        identity: None,
        image_sequence: None,
    }
}

/// 첫 원본으로 시퀀스를 만들고 두 번째 원본을 가져온 프로젝트.
fn project(second: MediaInfo) -> (Project, AssetId) {
    let mut p = Project::new();
    p.load_media(media("바다", 2));
    p.apply(EditCommand::Import(second)).unwrap();
    let id = p.assets().last().unwrap().id;
    (p, id)
}

fn audio_tracks(p: &Project) -> Vec<Vec<(ClipId, Vec<u16>)>> {
    p.sequence()
        .unwrap()
        .audio_tracks()
        .iter()
        .map(|t| t.clips().iter().map(|c| (c.id, c.channels.clone())).collect())
        .collect()
}

/// `asset`을 A`track`(0부터)의 `at`에 덮어 놓는다(영상은 V1).
fn place(p: &mut Project, asset: AssetId, track: usize, at: i64) -> Result<(), EditError> {
    let seq = p.sequence().unwrap();
    let (v1, a) = (seq.video_tracks()[0].id, seq.audio_tracks()[track].id);
    p.apply(EditCommand::Place {
        asset,
        source_in: Tick(0),
        frames: 30,
        at: SeqFrame(at),
        video: Some(PlaceTrack::Track(v1)),
        audio: Some(PlaceTrack::Track(a)),
        insert: false,
    })
}

fn set_map(p: &mut Project, asset: AssetId, map: Option<ChannelMap>) -> Result<(), EditError> {
    p.apply(EditCommand::SetChannelMap { asset, map })
}

#[test]
fn channel_maps_follow_the_clip_channel_format() {
    let clips = |f, n| ChannelMap::for_format(f, n).clips;
    // 모노는 채널마다 클립 하나, 스테레오는 두 채널씩(남는 채널은 모노 클립), 5.1과 적응형은 하나에 모두.
    assert_eq!(clips(AudioChannels::Mono, 3), [vec![0], vec![1], vec![2]]);
    assert_eq!(clips(AudioChannels::Stereo, 5), [vec![0, 1], vec![2, 3], vec![4]]);
    assert_eq!(clips(AudioChannels::Surround51, 6), [vec![0, 1, 2, 3, 4, 5]]);
    assert_eq!(clips(AudioChannels::Adaptive, 4), [vec![0, 1, 2, 3]]);
    assert!(ChannelMap::for_format(AudioChannels::Mono, 2).fits(2));
    let bad = |clips: Vec<Vec<u16>>| ChannelMap {
        format: AudioChannels::Mono,
        clips,
    };
    assert!(!bad(vec![vec![0], vec![]]).fits(2), "every clip needs a channel");
    assert!(!bad(vec![vec![2]]).fits(2), "channels are below the source's count");
    assert!(!bad(Vec::new()).fits(2));
}

#[test]
fn a_project_item_map_places_one_linked_clip_per_entry_on_the_tracks_below() {
    let (mut p, asset) = project(media("인터뷰", 2));
    let before = audio_tracks(&p);
    set_map(&mut p, asset, Some(ChannelMap::for_format(AudioChannels::Mono, 2))).unwrap();
    assert_eq!(p.history().last().unwrap().label, "오디오 채널 수정");
    // 이미 놓인 클립은 그대로다.
    assert_eq!(audio_tracks(&p), before);
    place(&mut p, asset, 0, 400).unwrap();
    let seq = p.sequence().unwrap();
    let a1 = seq.audio_tracks()[0].clips().last().unwrap();
    let a2 = seq.audio_tracks()[1].clips().last().unwrap();
    assert_eq!((a1.channels.clone(), a2.channels.clone()), (vec![0], vec![1]));
    // 영상과 두 소리가 한 묶음이다.
    let v1 = seq.video_tracks()[0].clips().last().unwrap();
    assert!(v1.link.is_some() && v1.link == a1.link && a1.link == a2.link);
    assert_eq!(a2.start, SeqFrame(400));
}

#[test]
fn placing_more_clips_than_there_are_tracks_adds_tracks_at_the_bottom() {
    let (mut p, asset) = project(media("현장", 4));
    assert_eq!(p.sequence().unwrap().audio_tracks().len(), 3);
    set_map(&mut p, asset, Some(ChannelMap::for_format(AudioChannels::Mono, 4))).unwrap();
    // A2에 놓으면 A2–A5가 필요하다.
    place(&mut p, asset, 1, 400).unwrap();
    let tracks = audio_tracks(&p);
    assert_eq!(tracks.len(), 5);
    let names: Vec<String> = p
        .sequence()
        .unwrap()
        .audio_tracks()
        .iter()
        .map(|t| t.name.clone())
        .collect();
    assert_eq!(names, ["A1", "A2", "A3", "A4", "A5"]);
    let picks: Vec<Vec<u16>> = tracks[1..].iter().map(|t| t.last().unwrap().1.clone()).collect();
    assert_eq!(picks, [vec![0], vec![1], vec![2], vec![3]]);
    // 되돌리면 새 트랙도 사라진다(한 단계).
    p.undo();
    assert_eq!(audio_tracks(&p).len(), 3);
    // 클립 하나뿐인 맵(적응형)은 그 클립 하나다.
    set_map(&mut p, asset, Some(ChannelMap::for_format(AudioChannels::Adaptive, 4))).unwrap();
    place(&mut p, asset, 0, 400).unwrap();
    assert_eq!(audio_tracks(&p)[0].last().unwrap().1, [0, 1, 2, 3]);
    assert!(audio_tracks(&p)[1].is_empty() || audio_tracks(&p)[1].last().unwrap().1.is_empty());
}

#[test]
fn the_default_stereo_map_is_no_map_and_bad_maps_are_refused() {
    let (mut p, asset) = project(media("인터뷰", 2));
    let map_of = |p: &Project| p.asset(asset).unwrap().channel_map.clone();
    set_map(&mut p, asset, Some(ChannelMap::for_format(AudioChannels::Mono, 2))).unwrap();
    // 기본 스테레오 맵(첫 두 채널의 클립 하나)은 맵을 지운다.
    set_map(&mut p, asset, Some(ChannelMap::for_format(AudioChannels::Stereo, 2))).unwrap();
    assert_eq!(map_of(&p), None);
    assert_eq!(set_map(&mut p, asset, None), Err(EditError::Unchanged));
    let swapped = ChannelMap {
        format: AudioChannels::Stereo,
        clips: vec![vec![1, 0]],
    };
    set_map(&mut p, asset, Some(swapped.clone())).unwrap();
    assert_eq!(map_of(&p), Some(swapped.clone()));
    // 저장했다 열어도 남고, 맵이 없으면 파일에 쓰지 않는다.
    assert_eq!(
        Project::from_json(&p.to_json())
            .unwrap()
            .asset(asset)
            .unwrap()
            .channel_map,
        Some(swapped)
    );
    let steps = p.history().len();
    let bad = ChannelMap {
        format: AudioChannels::Mono,
        clips: vec![vec![0], vec![2]],
    };
    assert_eq!(
        set_map(&mut p, asset, Some(bad)),
        Err(EditError::BadChannels { channels: 2 })
    );
    assert_eq!(p.history().len(), steps);
    set_map(&mut p, asset, None).unwrap();
    assert!(!p.to_json().contains("channel_map"));
}

#[test]
fn timeline_clips_play_the_channels_they_pick() {
    let (mut p, _) = project(media("인터뷰", 2));
    let seq = p.sequence().unwrap();
    let (v, a) = (seq.video_tracks()[0].clips()[0].id, seq.audio_tracks()[0].clips()[0].id);
    let set = |p: &mut Project, clips: &[ClipId], channels: &[u16]| {
        p.apply(EditCommand::SetClipChannels {
            clips: clips.to_vec(),
            channels: channels.to_vec(),
        })
    };
    // 영상 클립은 건너뛰고 소리 클립만 바뀐다.
    set(&mut p, &[v, a], &[1]).unwrap();
    assert_eq!(p.history().last().unwrap().label, "오디오 채널 수정");
    assert_eq!(audio_tracks(&p)[0][0].1, [1]);
    assert!(p.sequence().unwrap().clip(v).unwrap().1.channels.is_empty());
    assert_eq!(set(&mut p, &[a], &[1]), Err(EditError::Unchanged));
    assert_eq!(set(&mut p, &[v], &[1]), Err(EditError::NothingSelected));
    // 계획은 고른 채널을 담은 원본을 읽는다(영상은 원래 원본).
    let plan = p.render_plan().unwrap();
    let source = plan.audio[0].segments[0].asset.unwrap();
    assert_eq!(source, AssetId(PICKED_SOURCE));
    let picked = plan.asset(source).unwrap();
    assert_eq!(picked.channel_map.as_ref().unwrap().clips, [vec![1]]);
    assert!(picked.info.video.is_none());
    assert_eq!(plan.segments[0].asset, Some(p.assets()[0].id));
    // 나누면 두 조각이 같은 채널을 재생하고, 같은 원본의 이웃 조각은 하나로 읽는다.
    p.apply(EditCommand::AddEdit { at: SeqFrame(100) }).unwrap();
    assert_eq!(audio_tracks(&p)[0][1].1, [1]);
    let plan = p.render_plan().unwrap();
    assert_eq!(plan.audio[0].segments.len(), 1);
    // 한 조각만 바꾸면 계획에서 두 원본으로 나뉜다.
    let right = audio_tracks(&p)[0][1].0;
    set(&mut p, &[right], &[]).unwrap();
    let plan = p.render_plan().unwrap();
    let assets: Vec<_> = plan.audio[0].segments.iter().map(|s| s.asset).collect();
    assert_eq!(assets, [Some(AssetId(PICKED_SOURCE)), Some(p.assets()[0].id)]);
    // 프로젝트 항목의 맵은 계획의 원본에 들어가지 않는다(놓을 때만 쓴다).
    let first = p.assets()[0].id;
    set_map(&mut p, first, Some(ChannelMap::for_format(AudioChannels::Mono, 2))).unwrap();
    assert!(p.render_plan().unwrap().asset(first).unwrap().channel_map.is_none());
    // 저장했다 열어도 남는다.
    let reopened = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(audio_tracks(&reopened)[0][0].1, [1]);
}

#[test]
fn breakout_to_mono_makes_one_mono_item_per_channel() {
    let (mut p, stereo) = project(media("인터뷰", 2));
    p.apply(EditCommand::Import(media("현장", 3))).unwrap();
    let three = p.assets().last().unwrap().id;
    let before = p.assets().len();
    p.apply(EditCommand::BreakoutToMono {
        assets: vec![stereo, three],
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "모노로 분리");
    let made = &p.assets()[before..];
    let names: Vec<String> = made.iter().map(|a| a.name()).collect();
    assert_eq!(
        names,
        [
            "인터뷰.mp4 왼쪽",
            "인터뷰.mp4 오른쪽",
            "현장.mp4 채널 1",
            "현장.mp4 채널 2",
            "현장.mp4 채널 3"
        ]
    );
    let maps: Vec<Vec<Vec<u16>>> = made.iter().map(|a| a.channel_map.clone().unwrap().clips).collect();
    assert_eq!(
        maps,
        [
            vec![vec![0]],
            vec![vec![1]],
            vec![vec![0]],
            vec![vec![1]],
            vec![vec![2]]
        ]
    );
    assert!(
        made.iter()
            .all(|a| a.channel_map.as_ref().unwrap().format == AudioChannels::Mono)
    );
    // 오른쪽 항목을 놓으면 그 채널만 재생하는 클립 하나다.
    let right = made[1].id;
    place(&mut p, right, 0, 400).unwrap();
    assert_eq!(audio_tracks(&p)[0].last().unwrap().1, [1]);
    // 이름은 저장했다 열어도 남는다.
    let reopened = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(reopened.asset(right).unwrap().name(), "인터뷰.mp4 오른쪽");
    // 소리가 없는 원본만 고르면 받지 않는다.
    let silent = MediaInfo {
        audio: None,
        ..media("그림", 2)
    };
    p.apply(EditCommand::Import(silent)).unwrap();
    let silent = p.assets().last().unwrap().id;
    assert_eq!(
        p.apply(EditCommand::BreakoutToMono { assets: vec![silent] }),
        Err(EditError::NoAudio)
    );
    // 한 단계로 되돌린다.
    p.undo();
    p.undo();
    p.undo();
    assert_eq!(p.assets().len(), before);
}

#[test]
fn crossfades_read_each_side_with_its_own_channels() {
    let (mut p, _) = project(media("인터뷰", 2));
    p.apply(EditCommand::AddEdit { at: SeqFrame(100) }).unwrap();
    let a = audio_tracks(&p)[0].clone();
    p.apply(EditCommand::SetClipChannels {
        clips: vec![a[1].0],
        channels: vec![0],
    })
    .unwrap();
    p.set_playhead(SeqFrame(100));
    p.apply(EditCommand::ApplyTransition {
        kind: katarina_core::TransitionKind::ConstantPower,
        at: SeqFrame(100),
        clips: Vec::new(),
    })
    .unwrap();
    let plan = p.render_plan().unwrap();
    let mix = plan.audio[0].segments.iter().find_map(|s| s.mix).expect("a crossfade");
    assert_eq!(mix.asset, AssetId(PICKED_SOURCE));
    let outgoing = plan.audio[0].segments.iter().find(|s| s.mix.is_some()).unwrap();
    assert_eq!(outgoing.asset, Some(p.assets()[0].id));
}
