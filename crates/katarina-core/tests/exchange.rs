//! 타임라인 문서(FCP7 XML, FCPXML, OTIO): 쓰고 다시 읽으면 같은 타임라인이고, 가져오면 같은 시퀀스가 된다.
//! 형식마다 담지 못하는 것(FCPXML의 트랙 상태·오디오 채널·오디오 전환, FCP7·FCPXML의 마커 색)은 비교에서 뺀다.

use std::path::{Path, PathBuf};

use katarina_core::exchange::{Fade, Format, Item, Lane, Mark, Media, Timeline};
use katarina_core::{
    AudioStreamInfo, EditCommand, FrameRate, Label, MediaInfo, MediaKind, Project, SeqFrame, Tick, TransitionKind,
    VideoStreamInfo,
};

fn ntsc() -> FrameRate {
    FrameRate::new(30_000, 1001).unwrap()
}

fn frames(n: i64) -> Tick {
    ntsc().frame_to_tick(n)
}

fn item(media: usize, start: i64, length: i64, source: i64, speed: f64) -> Item {
    Item {
        media,
        name: format!("클립 {start}"),
        start,
        frames: length,
        source_in: frames(source),
        speed,
        enabled: true,
        link: None,
        channel: None,
        gain: None,
    }
}

/// 영상(소리 있음), 소리 파일, 사진. V1에 디졸브로 이은 두 클립(뒤는 200%, 끝에 페이드 아웃), V2에 사진과 프레임
/// 고정, A1에 V1과 연결된 소리와 크로스페이드, A2에 둘째 채널만 듣는 소리와 역방향 클립.
fn sample() -> Timeline {
    let media = vec![
        Media {
            path: PathBuf::from("/영상/바다 1.mov"),
            name: "바다 1.mov".into(),
            kind: MediaKind::Movie,
            rate: ntsc(),
            length: frames(3000),
            picture: Some((1920, 1080)),
            sound: Some((48_000, 2)),
        },
        Media {
            path: PathBuf::from("/영상/소리&말.wav"),
            name: "소리&말.wav".into(),
            kind: MediaKind::AudioOnly,
            rate: ntsc(),
            length: frames(1200),
            picture: None,
            sound: Some((48_000, 2)),
        },
        Media {
            path: PathBuf::from("/영상/표지.png"),
            name: "표지.png".into(),
            kind: MediaKind::Still,
            rate: ntsc(),
            length: frames(150),
            picture: Some((1920, 1080)),
            sound: None,
        },
    ];
    let linked = |mut i: Item, link: u32| {
        i.link = Some(link);
        i
    };
    let v1 = Lane {
        clips: vec![
            linked(item(0, 0, 100, 10, 1.0), 1),
            linked(item(0, 100, 100, 300, 2.0), 2),
        ],
        fades: vec![
            Fade {
                kind: TransitionKind::CrossDissolve,
                from: Some(0),
                to: Some(1),
                frames: 30,
                before: 15,
            },
            Fade {
                kind: TransitionKind::DipToBlack,
                from: Some(1),
                to: None,
                frames: 20,
                before: 20,
            },
        ],
        ..Lane::default()
    };
    let mut held = item(0, 120, 30, 500, 0.0);
    held.enabled = false;
    let v2 = Lane {
        locked: true,
        clips: vec![item(2, 50, 30, 0, 1.0), held],
        ..Lane::default()
    };
    let a1 = Lane {
        clips: vec![
            linked(item(0, 0, 100, 10, 1.0), 1),
            linked(item(0, 100, 100, 300, 2.0), 2),
        ],
        fades: vec![Fade {
            kind: TransitionKind::ConstantGain,
            from: Some(0),
            to: Some(1),
            frames: 10,
            before: 5,
        }],
        ..Lane::default()
    };
    let mut voice = item(1, 30, 300, 40, 1.0);
    voice.channel = Some(1);
    // 둘째 채널을 듣는 클립이 있는 파일의 다른 클립은 FCP7 XML에서 채널을 밝혀야 한다(번호 1이 둘 다를 뜻한다).
    let mut reversed = item(1, 400, 60, 100, -1.0);
    reversed.channel = Some(0);
    let a2 = Lane {
        enabled: false,
        clips: vec![voice, reversed],
        ..Lane::default()
    };
    Timeline {
        name: "편집 <최종> & 끝".into(),
        rate: ntsc(),
        width: 1920,
        height: 1080,
        sample_rate: 48_000,
        media,
        video: vec![v1, v2],
        audio: vec![a1, a2],
        markers: vec![
            Mark {
                at: 45,
                len: 0,
                name: "하나".into(),
                comment: "메모 \"따옴표\"".into(),
                color: Label::Rose,
            },
            Mark {
                at: 200,
                len: 30,
                name: "둘".into(),
                comment: String::new(),
                color: Label::Green,
            },
        ],
    }
}

/// 비교할 수 있게: 파일은 경로 순으로, 연결 번호는 나온 순서로 다시 매기고, 형식이 담지 못하는 것은 기본값으로.
fn canon(t: &Timeline, format: Format) -> Timeline {
    let mut t = t.clone();
    let mut order: Vec<usize> = (0..t.media.len()).collect();
    order.sort_by(|a, b| t.media[*a].path.cmp(&t.media[*b].path));
    t.media = order.iter().map(|&i| t.media[i].clone()).collect();
    for c in t.video.iter_mut().chain(&mut t.audio).flat_map(|l| &mut l.clips) {
        c.media = order.iter().position(|&i| i == c.media).unwrap();
    }
    let mut seen: Vec<u32> = Vec::new();
    for lane in t.video.iter_mut().chain(&mut t.audio) {
        for c in &mut lane.clips {
            c.link = c.link.map(|l| match seen.iter().position(|x| *x == l) {
                Some(i) => i as u32 + 1,
                None => {
                    seen.push(l);
                    seen.len() as u32
                }
            });
        }
    }
    if format != Format::Otio {
        for m in &mut t.markers {
            m.color = Label::Green;
        }
    }
    if format == Format::Fcpxml {
        // 빈 트랙은 FCPXML에 없다.
        for lanes in [&mut t.video, &mut t.audio] {
            while lanes.last().is_some_and(|l| l.clips.is_empty()) {
                lanes.pop();
            }
        }
        for lane in t.video.iter_mut().chain(&mut t.audio) {
            (lane.enabled, lane.locked) = (true, false);
        }
        for lane in &mut t.audio {
            lane.fades.clear();
            for c in &mut lane.clips {
                c.channel = None;
            }
        }
    }
    for m in &mut t.media {
        (m.rate, m.length, m.picture, m.sound) = (ntsc(), Tick(0), None, None);
    }
    t
}

#[test]
fn every_format_reads_back_what_it_wrote() {
    let original = sample();
    assert_eq!(Format::Fcpxml.losses(&original).len(), 3);
    assert!(Format::Otio.losses(&original).is_empty());
    for format in Format::ALL {
        let text = format.write(&original);
        let (read, warnings) = format
            .read(&text, Path::new("/문서"))
            .unwrap_or_else(|e| panic!("{format:?}: {e}"));
        assert!(warnings.is_empty(), "{format:?}: {warnings:?}");
        assert_eq!(canon(&read, format), canon(&original, format), "{format:?}\n{text}");
        let kinds: Vec<MediaKind> = canon(&read, format).media.iter().map(|m| m.kind).collect();
        assert_eq!(
            kinds,
            [MediaKind::Movie, MediaKind::AudioOnly, MediaKind::Still],
            "{format:?}"
        );
    }
}

#[test]
fn documents_from_other_programs_are_read() {
    // 프리미어가 쓰는 꼴: 전환 옆 클립의 시작·끝은 −1, 파일은 처음 한 번만, 상대 경로.
    let fcp7 = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE xmeml>
<xmeml version="5">
<project><name>p</name><children>
<sequence id="s"><name>시퀀스</name><rate><timebase>24</timebase><ntsc>TRUE</ntsc></rate>
<media><video><format><samplecharacteristics><width>1280</width><height>720</height></samplecharacteristics></format>
<track>
 <clipitem id="c1"><name>A</name><start>0</start><end>-1</end><in>0</in><out>48</out>
  <file id="f1"><name>a.mov</name><pathurl>media/a%20b.mov</pathurl><rate><timebase>24</timebase><ntsc>TRUE</ntsc></rate><duration>1000</duration>
  <media><video><samplecharacteristics><width>1280</width><height>720</height></samplecharacteristics></video></media></file>
 </clipitem>
 <transitionitem><start>36</start><end>60</end><alignment>center</alignment><effect><name>Cross Dissolve</name></effect></transitionitem>
 <clipitem id="c2"><name>B</name><start>-1</start><end>96</end><in>100</in><out>148</out><file id="f1"/></clipitem>
 <generatoritem id="g"><name>Slug</name><start>96</start><end>120</end></generatoritem>
</track></video></media>
<marker><name>m</name><in>10</in><out>-1</out></marker>
</sequence></children></project></xmeml>"#;
    let (t, warnings) = Format::Fcp7Xml.read(fcp7, Path::new("/docs")).unwrap();
    assert_eq!(t.rate, FrameRate::new(24_000, 1001).unwrap());
    assert_eq!((t.width, t.height), (1280, 720));
    assert_eq!(t.media.len(), 1);
    assert_eq!(t.media[0].path, Path::new("/docs/media/a b.mov"));
    let clips: Vec<(i64, i64)> = t.video[0].clips.iter().map(|c| (c.start, c.frames)).collect();
    assert_eq!(clips, [(0, 48), (48, 48)]);
    assert_eq!(t.video[0].fades[0].before, 12);
    assert_eq!(t.markers[0].at, 10);
    assert_eq!(warnings.len(), 1, "{warnings:?}");

    // Final Cut Pro가 쓰는 꼴: tcStart, 자산의 시작 타임코드, 연결 클립, 보조 스토리라인.
    let fcpxml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE fcpxml>
<fcpxml version="1.11">
<resources>
 <format id="r1" frameDuration="1/25s" width="1920" height="1080"/>
 <asset id="r2" name="a" start="3600s" duration="100s" hasVideo="1" hasAudio="1" format="r1" audioChannels="2" audioRate="48000">
  <media-rep kind="original-media" src="file:///Volumes/A/a.mov"/>
 </asset>
</resources>
<library><event name="e"><project name="편집">
<sequence format="r1" tcStart="3600s" audioRate="48k"><spine>
 <asset-clip ref="r2" offset="3600s" start="3610s" duration="4s">
  <asset-clip ref="r2" lane="1" offset="3611s" start="3650s" duration="1s" srcEnable="video"/>
  <spine lane="2" offset="3612s">
   <asset-clip ref="r2" offset="0s" start="3600s" duration="1s"/>
   <asset-clip ref="r2" offset="1s" start="3700s" duration="1s"/>
  </spine>
  <marker start="3611s" duration="1/25s" value="표시"/>
 </asset-clip>
 <title name="t" offset="3604s" duration="1s"/>
</spine></sequence></project></event></library></fcpxml>"#;
    let (t, warnings) = Format::Fcpxml.read(fcpxml, Path::new("/")).unwrap();
    assert_eq!(t.rate, FrameRate::new(25, 1).unwrap());
    let v1 = &t.video[0].clips[0];
    assert_eq!(
        (v1.start, v1.frames, v1.source_in),
        (0, 100, Tick(10 * katarina_core::TICKS_PER_SECOND as i64))
    );
    assert_eq!(t.video[1].clips[0].start, 25);
    let v3: Vec<i64> = t.video[2].clips.iter().map(|c| c.start).collect();
    assert_eq!(v3, [50, 75]);
    assert_eq!(t.audio[0].clips.len(), 1, "the V1 clip's sound");
    assert_eq!(t.audio[0].clips[0].link, v1.link);
    assert_eq!(t.markers[0].at, 25);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
}

fn media_info(name: &str) -> MediaInfo {
    MediaInfo {
        path: PathBuf::from(format!("/videos/{name}.mp4")),
        kind: MediaKind::Movie,
        frame_rate: ntsc(),
        frame_count: 900,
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

#[test]
fn an_imported_document_becomes_the_same_sequence() {
    let mut p = Project::new();
    p.load_media(media_info("바다"));
    p.apply(EditCommand::AddEdit { at: SeqFrame(300) }).unwrap();
    p.apply(EditCommand::ApplyTransition {
        kind: TransitionKind::CrossDissolve,
        at: SeqFrame(300),
        clips: Vec::new(),
    })
    .unwrap();
    let second: Vec<_> = p
        .sequence()
        .unwrap()
        .tracks()
        .flat_map(|t| t.clips())
        .filter(|c| c.start.0 == 300)
        .map(|c| c.id)
        .collect();
    p.apply(EditCommand::SetSpeed {
        clips: second,
        speed: 5_000,
        reverse: true,
        maintain_pitch: false,
        ripple: false,
        duration: None,
    })
    .unwrap();
    p.apply(EditCommand::AddMarker { at: SeqFrame(30) }).unwrap();
    let assets = p.assets().len();
    let original = p.sequence().unwrap().id();
    let (model, warnings) = Timeline::from_sequence(p.sequence().unwrap(), p.assets());
    assert!(warnings.is_empty(), "{warnings:?}");
    for format in Format::ALL {
        let (read, _) = format.read(&format.write(&model), Path::new("/")).unwrap();
        let media = read.media.iter().map(Media::placeholder_info).collect();
        p.apply(EditCommand::ImportTimeline {
            timeline: Box::new(read),
            media,
        })
        .unwrap();
        assert_eq!(
            p.assets().len(),
            assets,
            "{format:?}: the file is already in the project"
        );
        let imported = p.sequence().unwrap();
        assert_ne!(imported.id(), original);
        let (again, _) = Timeline::from_sequence(imported, p.assets());
        let mut want = canon(&model, format);
        want.name = again.name.clone();
        assert_eq!(canon(&again, format), want, "{format:?}");
        assert_eq!(p.history().last().unwrap().label, "타임라인 가져오기");
    }
}

#[test]
fn missing_files_come_in_as_placeholders_and_odd_values_are_dropped() {
    let mut t = sample();
    // 겹친 클립과 길이 없는 클립은 빠진다.
    t.video[0].clips.push(item(0, 150, 100, 0, 1.0));
    t.video[1].clips.push(item(0, 500, 0, 0, 1.0));
    let (read, warnings) = Format::Fcp7Xml
        .read(&Format::Fcp7Xml.write(&t), Path::new("/"))
        .unwrap();
    assert_eq!(read.video[0].clips.len(), 2);
    assert_eq!(read.video[1].clips.len(), 2);
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    let info = read.media[0].placeholder_info();
    assert_eq!(info.path, Path::new("/영상/바다 1.mov"));
    assert!(info.video.is_some() && info.audio.is_some());
    let mut p = Project::new();
    let media = read.media.iter().map(Media::placeholder_info).collect();
    p.apply(EditCommand::ImportTimeline {
        timeline: Box::new(read),
        media,
    })
    .unwrap();
    assert_eq!(p.assets().len(), 3);
    assert_eq!(
        p.refresh_missing(|path| path.exists()).len(),
        3,
        "the files are not on disk"
    );
    assert_eq!(p.sequence().unwrap().name, "편집 <최종> & 끝");
}

#[test]
fn hostile_numbers_neither_panic_nor_reach_the_sequence() {
    let big = i64::MAX.to_string();
    let fcp7 = format!(
        r#"<xmeml version="4"><sequence id="s"><name>n</name><rate><timebase>99999999</timebase></rate>
<media><video><track>
<clipitem id="a"><start>{big}</start><end>-1</end><in>-{big}</in><out>{big}</out><pproTicksIn>{big}</pproTicksIn>
 <file id="f"><pathurl>file:///a.mov</pathurl><rate><timebase>0</timebase></rate><duration>{big}</duration></file>
 <filter><effect><effectid>timeremap</effectid><parameter><parameterid>speed</parameterid><value>1e308</value></parameter></effect></filter>
 <link><linkclipref>a</linkclipref></link></clipitem>
<transitionitem><start>-{big}</start><end>{big}</end><effect><name>Cross Dissolve</name></effect></transitionitem>
<clipitem id="b"><start>-1</start><end>{big}</end><in>0</in><out>{big}</out><file id="f"/></clipitem>
</track></video></media><marker><in>{big}</in><out>-{big}</out></marker></sequence></xmeml>"#
    );
    let fcpxml = format!(
        r#"<fcpxml version="1.10"><resources><format id="r1" frameDuration="1/0s"/><format id="r2" frameDuration="0/1s"/>
<asset id="a" start="-{big}s" duration="{big}s" hasVideo="1" hasAudio="1" format="r2"><media-rep src="file:///a.mov"/></asset></resources>
<library><event><project name="p"><sequence format="r1" tcStart="-{big}s"><spine>
<asset-clip ref="a" offset="{big}s" start="-{big}s" duration="{big}/1s">
 <timeMap><timept time="0s" value="-{big}s"/><timept time="1/{big}s" value="{big}s"/></timeMap>
 <asset-clip ref="a" lane="-{big}" offset="-{big}s" duration="{big}s"/>
 <spine lane="2147483647" offset="{big}s"><asset-clip ref="a" offset="{big}s" duration="{big}s"/></spine>
 <marker start="{big}s" duration="-{big}s"/>
</asset-clip>
<transition offset="-{big}s" duration="{big}s"/>
<asset-clip ref="a" offset="1s" duration="1e308s"/>
</spine></sequence></project></event></library></fcpxml>"#
    );
    let rt = |v: &str, r: &str| format!(r#"{{"OTIO_SCHEMA":"RationalTime.1","value":{v},"rate":{r}}}"#);
    let range = |s: &str, d: &str, r: &str| {
        format!(
            r#"{{"OTIO_SCHEMA":"TimeRange.1","start_time":{},"duration":{}}}"#,
            rt(s, r),
            rt(d, r)
        )
    };
    let otio = format!(
        r#"{{"OTIO_SCHEMA":"Timeline.1","name":"t","global_start_time":{},"tracks":{{"OTIO_SCHEMA":"Stack.1","children":[
{{"OTIO_SCHEMA":"Track.1","kind":"Video","children":[
 {{"OTIO_SCHEMA":"Gap.1","source_range":{}}},
 {{"OTIO_SCHEMA":"Transition.1","in_offset":{},"out_offset":{}}},
 {{"OTIO_SCHEMA":"Clip.2","name":"c","source_range":{},
   "effects":[{{"OTIO_SCHEMA":"LinearTimeWarp.1","time_scalar":1e308}}],
   "media_references":{{"DEFAULT_MEDIA":{{"OTIO_SCHEMA":"ExternalReference.1","target_url":"file:///a.mov","available_range":{}}}}},
   "active_media_reference_key":"DEFAULT_MEDIA","markers":[{{"OTIO_SCHEMA":"Marker.2","marked_range":{}}}]}},
 {{"OTIO_SCHEMA":"Clip.2","name":"d","source_range":{}}}
]}}]}}}}"#,
        rt("0", "0"),
        range("0", "1e308", "1e-308"),
        rt("-1e308", "24"),
        rt("1e308", "24"),
        range("-1e308", "1e308", "24"),
        range("0", "1e308", "0"),
        range("1e308", "-1e308", "24"),
        range("0", "9007199254740993", "1"),
    );
    for (format, text) in [(Format::Fcp7Xml, fcp7), (Format::Fcpxml, fcpxml), (Format::Otio, otio)] {
        let (read, warnings) = format
            .read(&text, Path::new("/"))
            .unwrap_or_else(|e| panic!("{format:?}: {e}"));
        assert!(!warnings.is_empty(), "{format:?}");
        let media = read.media.iter().map(Media::placeholder_info).collect();
        let mut p = Project::new();
        p.apply(EditCommand::ImportTimeline {
            timeline: Box::new(read),
            media,
        })
        .unwrap();
        let seq = p.sequence().unwrap();
        for clip in seq.tracks().flat_map(|t| t.clips()) {
            assert!(clip.end().0 < 24 * 60 * 60 * 240, "{format:?}: {clip:?}");
        }
    }
}

#[test]
fn clips_the_file_cannot_play_are_left_out_with_their_transitions() {
    let t = sample();
    let mut media: Vec<MediaInfo> = t.media.iter().map(Media::placeholder_info).collect();
    // 디스크의 바다 1.mov에는 소리만 있다.
    media[0].video = None;
    media[0].kind = MediaKind::AudioOnly;
    let mut p = Project::new();
    p.apply(EditCommand::ImportTimeline {
        timeline: Box::new(t),
        media,
    })
    .unwrap();
    let seq = p.sequence().unwrap();
    let v1 = &seq.video_tracks()[0];
    assert!(v1.clips().is_empty() && v1.transitions().is_empty());
    assert_eq!(seq.video_tracks()[1].clips().len(), 1, "the still stays, the hold goes");
    assert_eq!(seq.audio_tracks()[0].clips().len(), 2);
    assert_eq!(seq.audio_tracks()[0].transitions().len(), 1);
}
