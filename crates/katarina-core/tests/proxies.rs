//! 프록시(FilmCraft `crates/engine/src/proxies_tests.rs`): 항목에 붙이고 떼기, 같은 파일을 쓰는 항목도 함께,
//! 그림만 프록시에서 읽는 계획.

use std::path::{Path, PathBuf};

use katarina_core::{
    AudioStreamInfo, EditCommand, EditError, FrameRate, Hdr, MediaInfo, MediaKind, Project, Tick, VideoStreamInfo,
};

fn movie(name: &str) -> MediaInfo {
    MediaInfo {
        path: PathBuf::from(format!("/videos/{name}.mov")),
        kind: MediaKind::Movie,
        frame_rate: FrameRate::new(30, 1).unwrap(),
        frame_count: 300,
        video: Some(VideoStreamInfo {
            hdr: Some(Hdr::Hlg),
            interlaced: true,
            pixel_aspect: Some((4, 3)),
            index: 1,
            codec: "h264".into(),
            width: 1920,
            height: 1080,
            pix_fmt: "yuv420p10le".into(),
            color_space: Some("bt2020nc".into()),
        }),
        audio: Some(AudioStreamInfo {
            index: 2,
            codec: "pcm_s24le".into(),
            sample_rate: 48_000,
            channels: 4,
        }),
        notices: Vec::new(),
        timecode: None,
        synthetic: None,
        identity: None,
        image_sequence: None,
    }
}

#[test]
fn proxies_attach_to_every_item_of_the_file_and_only_the_picture_reads_them() {
    let mut p = Project::new();
    p.load_media(movie("바다"));
    let sea = p.assets()[0].id;
    p.apply(EditCommand::MakeSubclip {
        item: sea,
        name: "앞".into(),
        subclip: katarina_core::Subclip {
            start: Tick(0),
            end: Tick(katarina_core::TICKS_PER_SECOND as i64),
            restrict_trims: false,
        },
    })
    .unwrap();
    p.apply(EditCommand::Import(movie("산"))).unwrap();
    let mountain = p.assets()[2].id;
    let proxy = PathBuf::from("/videos/Proxies/바다_Proxy.mov");

    p.apply(EditCommand::AttachProxies {
        pairs: vec![(sea, proxy.clone())],
    })
    .unwrap();
    assert_eq!(p.history().last().unwrap().label, "프록시 연결");
    let proxies: Vec<Option<&Path>> = p.assets().iter().map(|a| a.proxy.as_deref()).collect();
    assert_eq!(
        proxies,
        [Some(proxy.as_path()), Some(proxy.as_path()), None],
        "the subclip shares the file"
    );
    assert_eq!(
        p.apply(EditCommand::AttachProxies {
            pairs: vec![(sea, proxy.clone())],
        }),
        Err(EditError::Unchanged)
    );

    // 그림을 읽는 계획: 파일이 있는 프록시만, SDR·순차 주사로 읽어 원래 크기로 늘린다. 소리는 원본 계획에서 읽는다.
    let plan = p.render_plan().unwrap();
    assert!(
        plan.with_proxies(&|_| false).is_none(),
        "a missing proxy file is not used"
    );
    let proxied = plan.with_proxies(&|path| path == proxy).unwrap();
    let asset = proxied.asset(sea).unwrap();
    assert_eq!(asset.info.path, proxy);
    let video = asset.info.video.as_ref().unwrap();
    assert_eq!((video.width, video.height, video.index), (1920, 1080, 0));
    assert_eq!(
        (video.hdr, video.interlaced, video.pixel_aspect),
        (None, false, Some((1, 1)))
    );
    assert_eq!(
        plan.asset(sea).unwrap().info.path,
        Path::new("/videos/바다.mov"),
        "the plan itself is untouched"
    );
    assert_eq!(asset.info.audio, plan.asset(sea).unwrap().info.audio);

    // 프록시 분리는 같은 파일의 항목 모두에서 뗀다. 프록시가 없는 항목만 고르면 바뀌는 것이 없다.
    assert_eq!(
        p.apply(EditCommand::DetachProxies { items: vec![mountain] }),
        Err(EditError::Unchanged)
    );
    let subclip = p.assets()[1].id;
    p.apply(EditCommand::DetachProxies { items: vec![subclip] }).unwrap();
    assert!(p.assets().iter().all(|a| a.proxy.is_none()));
    p.undo();
    assert!(p.assets()[0].proxy.is_some());

    // 저장하고 다시 열어도 붙어 있다.
    let saved = p.to_json();
    let opened = Project::from_json(&saved).unwrap();
    assert_eq!(opened.assets()[1].proxy.as_deref(), Some(proxy.as_path()));
}
