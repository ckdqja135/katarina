//! AAF·OMF: 타임라인을 문서로 쓰고 다시 읽으면 같은 타임라인이고, 문서 안에 넣은 소리는 같은 바이트로 꺼내지며,
//! 망가진 파일은 패닉하지 않는다.

use std::path::{Path, PathBuf};

use katarina_core::exchange::comp::{self, Essence, EssenceData, ExportOptions};
use katarina_core::exchange::{Fade, Gain, Item, Lane, Mark, Media, Timeline, aaf, omf};
use katarina_core::{EditCommand, FrameRate, Label, MediaKind, Project, Tick, TransitionKind};

fn pal() -> FrameRate {
    FrameRate::new(25, 1).unwrap()
}

fn frames(n: i64) -> Tick {
    pal().frame_to_tick(n)
}

fn item(media: usize, start: i64, length: i64, source: i64) -> Item {
    Item {
        media,
        name: format!("클립 {start}"),
        start,
        frames: length,
        source_in: frames(source),
        speed: 1.0,
        enabled: true,
        link: None,
        channel: None,
        gain: None,
    }
}

/// 영상(소리 있음)과 소리 파일. V1에 디졸브로 이은 두 클립과 끝의 페이드 아웃, A1에 V1과 연결된 소리(크로스페이드,
/// 고정 볼륨, 볼륨 키프레임), A2에 둘째 채널과 첫째 채널만 듣는 클립.
fn sample() -> Timeline {
    let media = vec![
        Media {
            path: PathBuf::from("/영상/바다 1.mov"),
            name: "바다 1.mov".into(),
            kind: MediaKind::Movie,
            rate: pal(),
            length: frames(3000),
            picture: Some((1920, 1080)),
            sound: Some((48_000, 2)),
        },
        Media {
            path: PathBuf::from("/영상/소리&말.wav"),
            name: "소리&말.wav".into(),
            kind: MediaKind::AudioOnly,
            rate: pal(),
            length: frames(1200),
            picture: None,
            sound: Some((48_000, 2)),
        },
    ];
    let linked = |mut i: Item, link: u32| {
        i.link = Some(link);
        i
    };
    let v1 = Lane {
        clips: vec![linked(item(0, 0, 100, 10), 1), linked(item(0, 100, 100, 300), 2)],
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
    let mut a = linked(item(0, 0, 100, 10), 1);
    a.gain = Some(Gain::Constant(0.5));
    let mut b = linked(item(0, 100, 100, 300), 2);
    b.gain = Some(Gain::Varying {
        linear: true,
        points: vec![(0, 1.0), (frames(50).0, 0.25)],
    });
    let a1 = Lane {
        clips: vec![a, b],
        fades: vec![Fade {
            kind: TransitionKind::ConstantGain,
            from: Some(0),
            to: Some(1),
            frames: 10,
            before: 5,
        }],
        ..Lane::default()
    };
    let mut voice = item(1, 30, 300, 40);
    voice.channel = Some(1);
    let mut left = item(1, 400, 60, 100);
    left.channel = Some(0);
    let a2 = Lane {
        clips: vec![voice, left],
        ..Lane::default()
    };
    Timeline {
        name: "편집 <최종> & 끝".into(),
        rate: pal(),
        width: 1920,
        height: 1080,
        sample_rate: 48_000,
        media,
        video: vec![v1],
        audio: vec![a1, a2],
        markers: vec![
            Mark {
                at: 45,
                len: 0,
                name: "하나".into(),
                comment: "메모".into(),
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

fn read_back(bytes: &[u8], is_aaf: bool, folder: &Path) -> (Timeline, Vec<comp::Extracted>, Vec<String>) {
    let mut warnings = Vec::new();
    let doc = if is_aaf {
        aaf::read(bytes, Path::new("/문서"), &mut warnings)
    } else {
        omf::read(bytes, Path::new("/문서"), &mut warnings)
    }
    .unwrap();
    let (t, extracted) = comp::timeline(&doc, folder, &mut warnings).unwrap();
    (t, extracted, warnings)
}

#[test]
fn aaf_reads_back_what_it_wrote() {
    let original = sample();
    for small in [false, true] {
        let mut warnings = Vec::new();
        let doc = comp::document(&original, &ExportOptions::default(), &mut warnings);
        let bytes = aaf::write(&doc, small, &mut warnings).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(aaf::sniff(&bytes) && !omf::sniff(&bytes));
        // 복합 파일 머리의 섹터 크기(2의 거듭제곱): 작은 섹터는 512바이트.
        assert_eq!(u16::from_le_bytes([bytes[30], bytes[31]]), if small { 9 } else { 12 });
        // 같은 시퀀스는 같은 파일이다.
        assert_eq!(aaf::write(&doc, small, &mut warnings).unwrap(), bytes);
        let (read, extracted, warnings) = read_back(&bytes, true, Path::new("/꺼낸 소리"));
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(extracted.is_empty());
        let mut read = read;
        read.media.sort_by(|a, b| a.path.cmp(&b.path));
        // 파일 순서가 같아지면 클립의 번호도 같다(읽은 순서가 바다 → 소리라서).
        assert_eq!(read, original);
    }
}

/// 0.1dB 단위 값의 선형 배율(클립 볼륨의 단위).
fn db(tenths: i32) -> f64 {
    10f64.powf(f64::from(tenths) / 200.0)
}

#[test]
fn clip_volume_goes_through_the_sequence() {
    let original = sample();
    let mut p = Project::new();
    let media = original.media.iter().map(Media::placeholder_info).collect();
    p.apply(EditCommand::ImportTimeline {
        timeline: Box::new(original.clone()),
        media,
    })
    .unwrap();
    let (again, warnings) = Timeline::from_sequence(p.sequence().unwrap(), p.assets());
    assert!(warnings.is_empty(), "{warnings:?}");
    let gains: Vec<Option<Gain>> = again
        .audio
        .iter()
        .flat_map(|l| &l.clips)
        .map(|c| c.gain.clone())
        .collect();
    // 볼륨은 0.1dB 단위로 담긴다: 0.5 → −6.0dB, 0.25 → −12.0dB.
    assert_eq!(
        gains,
        [
            Some(Gain::Constant(db(-60))),
            Some(Gain::Varying {
                linear: true,
                points: vec![(0, 1.0), (frames(50).0, db(-120))],
            }),
            None,
            None,
        ]
    );
    // 볼륨을 담지 못하는 형식은 그렇다고 알린다.
    assert_eq!(
        katarina_core::exchange::Format::Otio.losses(&again),
        ["OpenTimelineIO에는 클립 볼륨을 쓰지 않습니다."]
    );
    // 비디오 클립에는 볼륨이 없다.
    assert!(again.video.iter().flat_map(|l| &l.clips).all(|c| c.gain.is_none()));
}

/// 문서 안에 넣을 소리: 클립이 쓰는 구간마다 표본 번호를 담은 16비트 스테레오 PCM.
fn essence(t: &Timeline, handles: i64) -> Vec<Essence> {
    comp::audio_needs(t, handles, false)
        .into_iter()
        .map(|n| {
            let first = n.start / 5_292_000;
            let count = (n.end - n.start) / 5_292_000;
            let pcm: Vec<u8> = (0..count)
                .flat_map(|i| {
                    let v = ((first + i) as i16).wrapping_mul(n.media as i16 + 1);
                    [v.to_le_bytes(), v.wrapping_neg().to_le_bytes()].concat()
                })
                .collect();
            Essence {
                media: n.media,
                channel: None,
                start: n.start,
                frames: count as u64,
                sample_rate: 48_000,
                bits: 16,
                channels: 2,
                data: EssenceData::Embedded(pcm),
            }
        })
        .collect()
}

#[test]
fn embedded_sound_comes_back_as_the_same_samples() {
    let original = sample();
    let handles = frames(10).0;
    let ess = essence(&original, handles);
    assert_eq!(ess.len(), 2);
    for is_aaf in [true, false] {
        let opts = ExportOptions {
            breakout: false,
            audio_only: !is_aaf,
            essence: ess.clone(),
        };
        let mut warnings = Vec::new();
        let doc = comp::document(&original, &opts, &mut warnings);
        let bytes = if is_aaf {
            aaf::write(&doc, false, &mut warnings)
        } else {
            omf::write(&doc, &mut warnings)
        }
        .unwrap();
        if is_aaf {
            assert!(warnings.is_empty(), "{warnings:?}");
        } else {
            assert_eq!(warnings, ["OMF에는 소리만 씁니다. 비디오 트랙은 빠졌습니다."]);
            assert!(omf::sniff(&bytes) && !aaf::sniff(&bytes));
        }
        let folder = Path::new("/꺼낸 소리");
        let (read, extracted, warnings) = read_back(&bytes, is_aaf, folder);
        assert!(warnings.is_empty(), "{is_aaf}: {warnings:?}");
        assert_eq!(extracted.len(), 2, "{is_aaf}");
        for e in &extracted {
            assert_eq!(e.path.parent(), Some(folder));
            let (pcm, ch, rate, bits) = parse_wav(&e.bytes);
            assert_eq!((ch, rate, bits), (2, 48_000, 16));
            assert!(
                ess.iter().any(|x| x.data == EssenceData::Embedded(pcm.clone())),
                "{is_aaf}: {}",
                e.path.display()
            );
        }
        assert_eq!(read.audio.len(), 2);
        for (got, want) in read.audio.iter().zip(&original.audio) {
            assert_eq!(got.fades, want.fades, "{is_aaf}");
            assert_eq!(got.clips.len(), want.clips.len());
            for (g, w) in got.clips.iter().zip(&want.clips) {
                let need = ess.iter().find(|e| e.media == w.media).unwrap();
                let path = &read.media[g.media].path;
                let e = extracted.iter().find(|e| &e.path == path).unwrap();
                assert_eq!(EssenceData::Embedded(parse_wav(&e.bytes).0), need.data);
                // 꺼낸 파일은 에센스의 처음에서 시작한다.
                assert_eq!(g.source_in.0, w.source_in.0 - need.start, "{is_aaf}");
                assert_eq!(
                    (g.start, g.frames, g.channel, &g.gain),
                    (w.start, w.frames, w.channel, &w.gain)
                );
            }
        }
        if !is_aaf {
            assert!(read.video.is_empty() && read.markers.is_empty());
        }
    }
}

/// WAVE 파일의 (PCM, 채널, 레이트, 비트): 시험이 쓰는 꼴(fmt 다음 data)만.
fn parse_wav(b: &[u8]) -> (Vec<u8>, u16, u32, u16) {
    assert_eq!(&b[..4], b"RIFF");
    let ch = u16::from_le_bytes([b[22], b[23]]);
    let rate = u32::from_le_bytes(b[24..28].try_into().unwrap());
    let bits = u16::from_le_bytes([b[34], b[35]]);
    let len = u32::from_le_bytes(b[40..44].try_into().unwrap()) as usize;
    (b[44..44 + len].to_vec(), ch, rate, bits)
}

#[test]
fn breakout_writes_a_mono_track_per_channel() {
    let original = sample();
    let opts = ExportOptions {
        breakout: true,
        ..ExportOptions::default()
    };
    let mut warnings = Vec::new();
    let doc = comp::document(&original, &opts, &mut warnings);
    let bytes = omf::write(&doc, &mut warnings).unwrap();
    let (read, _, _) = read_back(&bytes, false, Path::new("/꺼낸 소리"));
    // A1(스테레오)은 두 트랙, A2(채널 하나씩 듣는 클립)는 한 트랙이다.
    assert_eq!(read.audio.len(), 3);
    let channels: Vec<Vec<Option<u16>>> = read
        .audio
        .iter()
        .map(|l| l.clips.iter().map(|c| c.channel).collect())
        .collect();
    assert_eq!(channels, [vec![Some(0); 2], vec![Some(1); 2], vec![Some(1), Some(0)]]);
}

#[test]
fn damaged_files_neither_panic_nor_read_as_something_else() {
    let original = sample();
    let mut warnings = Vec::new();
    let opts = ExportOptions {
        essence: essence(&original, 0),
        ..ExportOptions::default()
    };
    let doc = comp::document(&original, &opts, &mut warnings);
    let files = [
        (true, aaf::write(&doc, true, &mut warnings).unwrap()),
        (false, omf::write(&doc, &mut warnings).unwrap()),
    ];
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for (is_aaf, bytes) in &files {
        let read = |b: &[u8]| {
            let mut w = Vec::new();
            let doc = if *is_aaf {
                aaf::read(b, Path::new("/"), &mut w)
            } else {
                omf::read(b, Path::new("/"), &mut w)
            };
            if let Ok(doc) = doc {
                let _ = comp::timeline(&doc, Path::new("/꺼낸 소리"), &mut w);
            }
        };
        for cut in (0..bytes.len()).step_by(bytes.len() / 97 + 1) {
            read(&bytes[..cut]);
        }
        for _ in 0..400 {
            let mut b = bytes.clone();
            for _ in 0..1 + next() % 8 {
                let at = (next() % b.len() as u64) as usize;
                b[at] = next() as u8;
            }
            read(&b);
        }
        assert!(aaf::read(b"not a file", Path::new("/"), &mut Vec::new()).is_err());
        assert!(omf::read(&[0; 64], Path::new("/"), &mut Vec::new()).is_err());
    }
}
