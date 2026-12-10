//! 미디어 브라우저에서 가져오기(FilmCraft `crates/engine/src/media_browser_tests.rs`): 파일은 맨 위에, 폴더는 그
//! 이름의 빈(하위 폴더는 그 안의 빈)으로, 한 번에 되돌린다.

use std::path::PathBuf;

use katarina_core::{
    AudioStreamInfo, EditCommand, EditError, FrameRate, ImportFolder, MediaInfo, MediaKind, Project, VideoStreamInfo,
};

fn media(name: &str, video: bool) -> MediaInfo {
    MediaInfo {
        path: PathBuf::from(format!("/media/{name}")),
        kind: if video { MediaKind::Movie } else { MediaKind::AudioOnly },
        frame_rate: FrameRate::new(25, 1).unwrap(),
        frame_count: 50,
        video: video.then(|| VideoStreamInfo {
            hdr: None,
            interlaced: false,
            pixel_aspect: None,
            index: 0,
            codec: "h264".into(),
            width: 640,
            height: 360,
            pix_fmt: "yuv420p".into(),
            color_space: None,
        }),
        audio: Some(AudioStreamInfo {
            index: u32::from(video),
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

fn name_of(p: &Project, id: katarina_core::AssetId) -> String {
    p.assets()
        .iter()
        .find(|a| a.id == id)
        .map(|a| a.info.path.file_name().unwrap().to_string_lossy().into_owned())
        .or_else(|| p.bins().iter().find(|b| b.id == id).map(|b| b.name.clone()))
        .unwrap()
}

#[test]
fn folders_become_nested_bins_in_one_undo_step() {
    let mut p = Project::new();
    assert_eq!(
        p.apply(EditCommand::ImportMedia {
            files: Vec::new(),
            folders: Vec::new()
        }),
        Err(EditError::NothingSelected)
    );
    p.apply(EditCommand::ImportMedia {
        // 첫 파일은 소리뿐이라 시퀀스는 영상이 있는 첫 파일로 만든다.
        files: vec![media("narration.wav", false)],
        folders: vec![ImportFolder {
            name: "Day 1".into(),
            media: vec![media("a.mov", true)],
            folders: vec![ImportFolder {
                name: "B-roll".into(),
                media: vec![media("b.mov", true), media("c.wav", false)],
                folders: Vec::new(),
            }],
        }],
    })
    .unwrap();

    let names: Vec<String> = p.assets().iter().map(|a| name_of(&p, a.id)).collect();
    assert_eq!(names, ["narration.wav", "a.mov", "b.mov", "c.wav"]);
    let bins: Vec<&str> = p.bins().iter().map(|b| b.name.as_str()).collect();
    assert_eq!(bins, ["Day 1", "B-roll"]);
    let (day, broll) = (p.bins()[0].id, p.bins()[1].id);
    let parent = |name: &str| {
        let id = p.assets().iter().find(|a| name_of(&p, a.id) == name).unwrap().id;
        p.bin_of(id).map(|b| name_of(&p, b))
    };
    assert_eq!(parent("narration.wav"), None);
    assert_eq!(parent("a.mov").as_deref(), Some("Day 1"));
    assert_eq!(parent("b.mov").as_deref(), Some("B-roll"));
    assert_eq!(parent("c.wav").as_deref(), Some("B-roll"));
    assert_eq!(p.bin_of(broll), Some(day));
    assert_eq!(p.bin_of(day), None);

    let seq = p.sequence().expect("영상이 있는 첫 파일로 시퀀스를 만든다");
    assert_eq!(seq.output().width, 640);

    // 한 번에 되돌리고 다시 한다.
    p.undo();
    assert!(p.assets().is_empty() && p.bins().is_empty() && p.sequence().is_none());
    p.redo();
    assert_eq!(p.assets().len(), 4);
    assert_eq!(p.bins().len(), 2);

    // 시퀀스가 있으면 더 만들지 않는다.
    p.apply(EditCommand::ImportMedia {
        files: vec![media("d.mov", true)],
        folders: Vec::new(),
    })
    .unwrap();
    assert_eq!(p.sequences().count(), 1);
}
