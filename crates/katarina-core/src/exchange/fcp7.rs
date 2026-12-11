//! Final Cut Pro 7 XML(`xmeml` 4, 프리미어 프로가 읽고 쓰는 것, FilmCraft `crates/interchange/src/fcp7.rs`).
//!
//! `sequence` ▸ `media` ▸ `video`·`audio` ▸ `track` ▸ `clipitem`·`transitionitem`. 시간은 시퀀스 `rate`(`timebase`와
//! `ntsc`)의 프레임이고, 원본 시작과 끝은 `pproTicksIn`·`pproTicksOut`(프리미어 틱, Katarina의 틱과 같다)으로도 써서
//! 정확히 되읽는다. 파일은 처음 나올 때 `file`에 모두 쓰고, 그다음은 `id`로 가리킨다. 속도·역방향·프레임 고정은
//! `Time Remap` 필터, 오디오 채널은 `sourcetrack`, 연결은 `link`다. 읽을 때는 프리미어가 전환 옆 클립에 쓰는
//! `start`·`end` −1도 받는다.

use std::collections::HashMap;
use std::path::Path;

use katarina_i18n::{t, tf};

use super::xml::{Element, Writer, parse};
use super::{
    Fade, Item, Lane, Mark, Media, Timeline, kind_of, path_to_url, ticks_of_frames, transition_kind, transition_name,
    url_to_path,
};
use crate::label::Label;
use crate::time::{FrameRate, Tick};
use crate::timeline::TransitionKind;

/// (timebase, ntsc).
fn timebase(rate: FrameRate) -> (u32, bool) {
    if rate.den() == 1001 {
        (rate.num() / 1000, true)
    } else {
        (rate.as_f64().round() as u32, false)
    }
}

fn write_rate(w: &mut Writer, rate: FrameRate) {
    let (base, ntsc) = timebase(rate);
    w.open("rate", &[]);
    w.text("timebase", base);
    w.text("ntsc", if ntsc { "TRUE" } else { "FALSE" });
    w.close();
}

fn read_rate(e: &Element) -> Option<FrameRate> {
    let rate = e.child("rate")?;
    let base = rate.integer("timebase").filter(|b| (1..=1000).contains(b))? as u32;
    if rate.flag("ntsc") == Some(true) {
        FrameRate::new(base * 1000, 1001)
    } else {
        FrameRate::new(base, 1)
    }
}

fn flag(on: bool) -> &'static str {
    if on { "TRUE" } else { "FALSE" }
}

/// 틱을 가까운 프레임으로.
fn frames(rate: FrameRate, t: Tick) -> i64 {
    rate.tick_to_frame(Tick(t.0 + rate.frame_to_tick(1).0 / 2))
}

pub(super) fn write(t: &Timeline) -> String {
    let rate = t.rate;
    let mut w = Writer::new("xmeml");
    w.open("xmeml", &[("version", "4".into())]);
    w.open("sequence", &[("id", "sequence-1".into())]);
    w.text("name", &t.name);
    let end = t
        .video
        .iter()
        .chain(&t.audio)
        .flat_map(|l| &l.clips)
        .map(Item::end)
        .max()
        .unwrap_or(0);
    w.text("duration", end);
    write_rate(&mut w, rate);
    w.open("timecode", &[]);
    write_rate(&mut w, rate);
    w.text("string", "00:00:00:00");
    w.text("frame", 0);
    w.text("displayformat", "NDF");
    w.close();
    w.open("media", &[]);
    // 클립마다 (xml id, 트랙 종류, 트랙 번호, 트랙 안 번호): 연결이 서로를 가리킨다.
    let mut ids: Vec<Vec<Vec<String>>> = vec![Vec::new(), Vec::new()];
    let mut n = 0;
    for (k, lanes) in [&t.video, &t.audio].into_iter().enumerate() {
        for lane in lanes {
            ids[k].push(
                lane.clips
                    .iter()
                    .map(|_| {
                        n += 1;
                        format!("clipitem-{n}")
                    })
                    .collect(),
            );
        }
    }
    let mut written: Vec<bool> = vec![false; t.media.len()];
    for (k, (lanes, tag)) in [(&t.video, "video"), (&t.audio, "audio")].into_iter().enumerate() {
        w.open(tag, &[]);
        if k == 1 {
            w.text("numOutputChannels", 2);
        }
        w.open("format", &[]);
        w.open("samplecharacteristics", &[]);
        if k == 0 {
            write_rate(&mut w, rate);
            w.text("width", t.width);
            w.text("height", t.height);
            w.text("anamorphic", "FALSE");
            w.text("pixelaspectratio", "square");
            w.text("fielddominance", "none");
        } else {
            w.text("depth", 16);
            w.text("samplerate", t.sample_rate);
        }
        w.close();
        w.close();
        for (li, lane) in lanes.iter().enumerate() {
            w.open("track", &[]);
            // 클립과 전환을 시간 순으로.
            let mut order: Vec<(i64, u8, usize)> =
                lane.clips.iter().enumerate().map(|(i, c)| (c.start, 1, i)).collect();
            for (i, f) in lane.fades.iter().enumerate() {
                order.push((fade_start(lane, f), 0, i));
            }
            order.sort_unstable();
            for (_, what, i) in order {
                if what == 1 {
                    write_clip(&mut w, t, lane, i, (k, li), &ids, &mut written);
                } else {
                    write_fade(&mut w, rate, lane, &lane.fades[i], k == 1);
                }
            }
            w.text("enabled", flag(lane.enabled));
            w.text("locked", flag(lane.locked));
            w.close();
        }
        w.close();
    }
    w.close(); // media
    for m in &t.markers {
        w.open("marker", &[]);
        w.text("name", &m.name);
        w.text("comment", &m.comment);
        w.text("in", m.at);
        w.text("out", if m.len > 0 { m.at + m.len } else { -1 });
        w.close();
    }
    w.finish()
}

/// 전환의 컷과 시작.
fn fade_cut(lane: &Lane, f: &Fade) -> i64 {
    match (f.from, f.to) {
        (Some(a), _) => lane.clips[a].end(),
        (None, Some(b)) => lane.clips[b].start,
        (None, None) => 0,
    }
}

fn fade_start(lane: &Lane, f: &Fade) -> i64 {
    fade_cut(lane, f) - f.before
}

fn write_fade(w: &mut Writer, rate: FrameRate, lane: &Lane, f: &Fade, audio: bool) {
    let start = fade_start(lane, f);
    let alignment = match (f.from, f.to) {
        (None, _) => "start-black",
        (_, None) => "end-black",
        _ if f.before == 0 => "start",
        _ if f.before == f.frames => "end",
        _ => "center",
    };
    w.open("transitionitem", &[]);
    write_rate(w, rate);
    w.text("start", start);
    w.text("end", start + f.frames);
    w.text("alignment", alignment);
    w.open("effect", &[]);
    let name = transition_name(f.kind);
    w.text("name", name);
    w.text("effectid", name);
    w.text("effectcategory", if audio { "Crossfade" } else { "Dissolve" });
    w.text("effecttype", "transition");
    w.text("mediatype", if audio { "audio" } else { "video" });
    w.close();
    w.close();
}

fn write_clip(
    w: &mut Writer,
    t: &Timeline,
    lane: &Lane,
    i: usize,
    (k, li): (usize, usize),
    ids: &[Vec<Vec<String>>],
    written: &mut [bool],
) {
    let rate = t.rate;
    let c = &lane.clips[i];
    let media = &t.media[c.media];
    let length = c.source_length(rate);
    let source_out = if c.speed == 0.0 {
        Tick(c.source_in.0 + rate.frame_to_tick(c.frames).0)
    } else {
        Tick(c.source_in.0 + length.0)
    };
    let in_f = frames(rate, c.source_in);
    // 보통 빠르기(와 프레임 고정)에서는 원본 길이가 기록 길이다(따로 반올림하면 한 프레임 어긋날 수 있다).
    let out_f = if c.speed == 0.0 || c.speed.abs() == 1.0 {
        in_f + c.frames
    } else {
        frames(rate, source_out)
    };
    w.open("clipitem", &[("id", ids[k][li][i].clone())]);
    w.text("masterclipid", format!("masterclip-{}", c.media + 1));
    w.text("name", &c.name);
    w.text("enabled", flag(c.enabled));
    w.text("duration", frames(rate, media.length).max(out_f));
    write_rate(w, rate);
    w.text("start", c.start);
    w.text("end", c.end());
    w.text("in", in_f);
    w.text("out", out_f);
    w.text("pproTicksIn", c.source_in.0);
    w.text("pproTicksOut", source_out.0);
    let fid = format!("file-{}", c.media + 1);
    if written[c.media] {
        w.empty("file", &[("id", fid)]);
    } else {
        written[c.media] = true;
        write_file(w, media, &fid);
    }
    if k == 1 {
        w.open("sourcetrack", &[]);
        w.text("mediatype", "audio");
        w.text("trackindex", c.channel.map_or(1, |ch| u32::from(ch) + 1));
        w.close();
    }
    if c.speed != 1.0 {
        w.open("filter", &[]);
        w.open("effect", &[]);
        w.text("name", "Time Remap");
        w.text("effectid", "timeremap");
        w.text("effectcategory", "motion");
        w.text("effecttype", "motion");
        w.text("mediatype", "video");
        for (id, value) in [
            ("variablespeed", "0".to_string()),
            ("speed", format!("{}", c.speed.abs() * 100.0)),
            ("reverse", flag(c.speed < 0.0).to_string()),
            ("frameblending", "FALSE".to_string()),
        ] {
            w.open("parameter", &[("authoringApp", "PremierePro".into())]);
            w.text("parameterid", id);
            w.text("name", id);
            w.text("value", value);
            w.close();
        }
        w.close();
        w.close();
    }
    if let Some(link) = c.link {
        for (kk, lanes) in [&t.video, &t.audio].into_iter().enumerate() {
            for (ll, other) in lanes.iter().enumerate() {
                for (cc, x) in other.clips.iter().enumerate() {
                    if x.link == Some(link) {
                        w.open("link", &[]);
                        w.text("linkclipref", &ids[kk][ll][cc]);
                        w.text("mediatype", if kk == 0 { "video" } else { "audio" });
                        w.text("trackindex", ll + 1);
                        w.text("clipindex", cc + 1);
                        w.close();
                    }
                }
            }
        }
    }
    w.close();
}

fn write_file(w: &mut Writer, m: &Media, id: &str) {
    w.open("file", &[("id", id.to_string())]);
    w.text("name", &m.name);
    w.text("pathurl", path_to_url(&m.path, true));
    write_rate(w, m.rate);
    w.text("duration", frames(m.rate, m.length));
    w.open("timecode", &[]);
    write_rate(w, m.rate);
    w.text("string", "00:00:00:00");
    w.text("frame", 0);
    w.text("displayformat", "NDF");
    w.close();
    w.open("media", &[]);
    if let Some((width, height)) = m.picture {
        w.open("video", &[]);
        w.open("samplecharacteristics", &[]);
        write_rate(w, m.rate);
        w.text("width", width);
        w.text("height", height);
        w.close();
        w.close();
    }
    if let Some((sample_rate, channels)) = m.sound {
        w.open("audio", &[]);
        w.open("samplecharacteristics", &[]);
        w.text("depth", 16);
        w.text("samplerate", sample_rate);
        w.close();
        w.text("channelcount", channels);
        w.close();
    }
    w.close();
    w.close();
}

/// 깊이 우선으로 처음 만나는 `name` 요소(`media`가 있는 시퀀스).
fn find_sequence(e: &Element) -> Option<&Element> {
    if e.name == "sequence" && e.child("media").is_some() {
        return Some(e);
    }
    e.children.iter().find_map(find_sequence)
}

fn collect_files<'a>(e: &'a Element, out: &mut HashMap<String, &'a Element>) {
    if e.name == "file"
        && let Some(id) = e.attr("id")
        && !e.children.is_empty()
    {
        out.entry(id.to_string()).or_insert(e);
    }
    for c in &e.children {
        collect_files(c, out);
    }
}

/// 읽은 전환: (트랙 안 시작, 끝, 정렬, 이름).
struct RawFade {
    start: i64,
    end: i64,
    alignment: String,
    name: String,
}

impl RawFade {
    /// 정렬에서 컷.
    fn cut(&self) -> i64 {
        match self.alignment.as_str() {
            "start" | "start-black" => self.start,
            "end" | "end-black" => self.end,
            _ => (self.start + self.end) / 2,
        }
    }
}

pub(super) fn read(text: &str, base: &Path, warnings: &mut Vec<String>) -> Result<Timeline, String> {
    let doc = parse(text)?;
    if doc.name != "xmeml" {
        return Err(t!("Final Cut Pro XML(xmeml)이 아닙니다.").into());
    }
    let seq = find_sequence(&doc).ok_or(t!("XML에 시퀀스가 없습니다."))?;
    let rate = read_rate(seq).unwrap_or_else(|| FrameRate::new(30, 1).expect("valid"));
    let chars = |kind: &str| seq.at(&format!("media/{kind}/format/samplecharacteristics"));
    let mut out = Timeline {
        name: seq.text_of("name").unwrap_or("").to_string(),
        rate,
        width: chars("video").and_then(|c| c.integer("width")).unwrap_or(1920) as u32,
        height: chars("video").and_then(|c| c.integer("height")).unwrap_or(1080) as u32,
        sample_rate: chars("audio").and_then(|c| c.integer("samplerate")).unwrap_or(48_000) as u32,
        media: Vec::new(),
        video: Vec::new(),
        audio: Vec::new(),
        markers: Vec::new(),
    };
    let mut files = HashMap::new();
    collect_files(&doc, &mut files);
    let mut file_media: HashMap<String, usize> = HashMap::new();
    // 클립 xml id → (종류, 트랙, 클립 번호)과 클립마다의 연결 목록.
    let mut placed: HashMap<String, (usize, usize, usize)> = HashMap::new();
    let mut link_lists: Vec<((usize, usize, usize), Vec<String>)> = Vec::new();
    let (mut unsupported, mut effects, mut ramps) = (0, false, false);
    for (k, kind) in ["video", "audio"].into_iter().enumerate() {
        let Some(section) = seq.at(&format!("media/{kind}")) else {
            continue;
        };
        for track in section.all("track") {
            let mut lane = Lane {
                enabled: track.flag("enabled").unwrap_or(true),
                locked: track.flag("locked").unwrap_or(false),
                ..Lane::default()
            };
            let li = if k == 0 { out.video.len() } else { out.audio.len() };
            let mut raw_fades: Vec<RawFade> = Vec::new();
            // 시작·끝이 −1인 클립은 문서에서 바로 앞·뒤에 있는 전환의 컷에서 정한다.
            let mut head_fade: Option<i64> = None;
            let mut open_end: Option<usize> = None;
            for el in &track.children {
                match el.name.as_str() {
                    "transitionitem" => {
                        let (Some(start), Some(end)) = (el.integer("start"), el.integer("end")) else {
                            continue;
                        };
                        let fade = RawFade {
                            start,
                            end,
                            alignment: el.text_of("alignment").unwrap_or("center").to_string(),
                            name: el
                                .at("effect/name")
                                .map(|n| n.text.trim().to_string())
                                .unwrap_or_else(|| "Cross Dissolve".into()),
                        };
                        if let Some(i) = open_end.take() {
                            let c = &mut lane.clips[i];
                            c.frames = fade.cut() - c.start;
                        }
                        head_fade = Some(fade.cut());
                        raw_fades.push(fade);
                    }
                    "clipitem" => {
                        let Some(file) = el.child("file") else {
                            unsupported += 1;
                            continue;
                        };
                        let file_id = file.attr("id").unwrap_or("").to_string();
                        let full = files.get(&file_id).copied().unwrap_or(file);
                        let Some(media) = media_index(full, &file_id, &mut out, &mut file_media, base, k == 1) else {
                            unsupported += 1;
                            continue;
                        };
                        let clip_rate = read_rate(el).unwrap_or(rate);
                        let (mut start, end) = (el.integer("start").unwrap_or(-1), el.integer("end").unwrap_or(-1));
                        if start < 0 {
                            start = head_fade.unwrap_or(-1);
                        }
                        head_fade = None;
                        let source_in = el
                            .integer("pproTicksIn")
                            .map(Tick)
                            .or_else(|| el.integer("in").map(|f| ticks_of_frames(clip_rate, f)))
                            .unwrap_or(Tick(0));
                        let (speed, other) = time_remap(el, &mut ramps);
                        effects |= other;
                        let channel = el
                            .all("sourcetrack")
                            .find(|s| s.text_of("mediatype") == Some("audio"))
                            .and_then(|s| s.integer("trackindex"))
                            .filter(|&i| (1..=64).contains(&i) && k == 1)
                            .map(|i| (i - 1) as u16);
                        let index = lane.clips.len();
                        if end < 0 {
                            open_end = Some(index);
                        }
                        lane.clips.push(Item {
                            media,
                            name: el.text_of("name").unwrap_or("").to_string(),
                            start,
                            frames: end - start,
                            source_in,
                            speed,
                            enabled: el.flag("enabled").unwrap_or(true),
                            link: None,
                            channel,
                            gain: None,
                        });
                        if let Some(id) = el.attr("id") {
                            placed.insert(id.to_string(), (k, li, index));
                        }
                        let links: Vec<String> = el
                            .all("link")
                            .filter_map(|l| l.text_of("linkclipref"))
                            .map(str::to_string)
                            .collect();
                        if links.len() > 1 {
                            link_lists.push(((k, li, index), links));
                        }
                    }
                    "generatoritem" => unsupported += 1,
                    _ => {}
                }
            }
            for f in raw_fades {
                lane.fades.extend(fade_between(&lane, &f, k == 1, warnings));
            }
            if k == 0 {
                out.video.push(lane);
            } else {
                out.audio.push(lane);
            }
        }
    }
    // 스테레오 클립도 `trackindex` 1을 쓰므로, 1은 같은 파일의 다른 클립이 더 큰 번호를 쓸 때(나눈 파일)만 채널
    // 0이다(FilmCraft와 같다).
    let split: Vec<usize> = out
        .audio
        .iter()
        .flat_map(|l| &l.clips)
        .filter(|c| c.channel.is_some_and(|ch| ch > 0))
        .map(|c| c.media)
        .collect();
    for c in out.audio.iter_mut().flat_map(|l| &mut l.clips) {
        if !split.contains(&c.media) {
            c.channel = None;
        }
    }
    // 연결: 같은 목록을 가리키는 클립끼리.
    let mut groups: HashMap<Vec<String>, u32> = HashMap::new();
    for (at, mut list) in link_lists {
        list.sort();
        if list.iter().filter(|id| placed.contains_key(*id)).count() < 2 {
            continue;
        }
        let next = groups.len() as u32 + 1;
        let group = *groups.entry(list).or_insert(next);
        let lanes = if at.0 == 0 { &mut out.video } else { &mut out.audio };
        lanes[at.1].clips[at.2].link = Some(group);
    }
    for m in seq.all("marker") {
        let Some(at) = m.integer("in") else { continue };
        let end = m.integer("out").unwrap_or(-1);
        out.markers.push(Mark {
            at,
            len: if end > at { end - at } else { 0 },
            name: m.text_of("name").unwrap_or("").to_string(),
            comment: m.text_of("comment").unwrap_or("").to_string(),
            color: Label::Green,
        });
    }
    if unsupported > 0 {
        warnings.push(tf!(
            "파일이 아닌 클립(생성기, 중첩 시퀀스) {unsupported}개는 가져오지 않았습니다.",
            unsupported
        ));
    }
    if effects {
        warnings.push(t!("Time Remap 말고 다른 필터는 가져오지 않았습니다.").into());
    }
    if ramps {
        warnings.push(t!("가변 속도(Time Remap 키프레임)는 고른 속도로 가져왔습니다.").into());
    }
    Ok(out)
}

/// `file` 요소의 미디어 번호(처음이면 더한다). 경로가 없으면 `None`.
fn media_index(
    file: &Element,
    id: &str,
    out: &mut Timeline,
    known: &mut HashMap<String, usize>,
    base: &Path,
    audio: bool,
) -> Option<usize> {
    if let Some(&i) = known.get(id).filter(|_| !id.is_empty()) {
        return Some(i);
    }
    let url = file.text_of("pathurl").filter(|u| !u.is_empty())?;
    let path = url_to_path(url, base);
    let index = match out.media.iter().position(|m| m.path == path) {
        Some(i) => i,
        None => {
            let rate = read_rate(file).unwrap_or(out.rate);
            let chars = |kind: &str| file.at(&format!("media/{kind}"));
            let picture = chars("video").and_then(|v| v.child("samplecharacteristics")).map(|s| {
                (
                    s.integer("width").unwrap_or(i64::from(out.width)) as u32,
                    s.integer("height").unwrap_or(i64::from(out.height)) as u32,
                )
            });
            let sound = chars("audio").map(|a| {
                (
                    a.at("samplecharacteristics/samplerate")
                        .and_then(|s| s.text.trim().parse::<u32>().ok())
                        .unwrap_or(48_000),
                    a.integer("channelcount").unwrap_or(2).clamp(1, 32) as u16,
                )
            });
            let (picture, sound) = match (picture, sound) {
                (None, None) if audio => (None, Some((48_000, 2))),
                (None, None) => (Some((out.width, out.height)), None),
                other => other,
            };
            out.media.push(Media {
                name: file
                    .text_of("name")
                    .filter(|n| !n.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| path.file_name().unwrap_or_default().to_string_lossy().into_owned()),
                kind: kind_of(&path, picture.is_some(), sound.is_some()),
                rate,
                length: ticks_of_frames(rate, file.integer("duration").unwrap_or(0).max(0)),
                picture,
                sound,
                path,
            });
            out.media.len() - 1
        }
    };
    if !id.is_empty() {
        known.insert(id.to_string(), index);
    }
    Some(index)
}

/// 클립의 Time Remap 필터: (속도, 다른 필터가 있는지).
fn time_remap(clip: &Element, ramps: &mut bool) -> (f64, bool) {
    let (mut speed, mut reverse, mut other) = (1.0, false, false);
    for effect in clip.all("filter").filter_map(|f| f.child("effect")) {
        if effect.text_of("effectid") != Some("timeremap") {
            other = true;
            continue;
        }
        for p in effect.all("parameter") {
            match p.text_of("parameterid") {
                Some("speed") => {
                    let v = p.number("value").unwrap_or(100.0);
                    speed = v.abs() / 100.0;
                    reverse |= v < 0.0;
                    *ramps |= p.child("keyframe").is_some();
                }
                Some("reverse") => reverse |= p.flag("value") == Some(true),
                Some("variablespeed") => *ramps |= p.flag("value") == Some(true),
                _ => {}
            }
        }
    }
    (if reverse { -speed } else { speed }, other)
}

/// 읽은 전환을 트랙의 클립 사이에: 구간 안의 이어 붙은 두 클립, 없으면 구간 안에서 시작하거나 끝나는 클립.
fn fade_between(lane: &Lane, f: &RawFade, audio: bool, warnings: &mut Vec<String>) -> Option<Fade> {
    let (start, end) = (f.start, f.end);
    if end <= start {
        return None;
    }
    let inside = |at: i64| start <= at && at <= end;
    let pair = lane.clips.iter().enumerate().find_map(|(a, x)| {
        let b = lane.clips.iter().position(|y| y.start == x.end() && x.frames > 0)?;
        inside(x.end()).then_some((Some(a), Some(b), x.end()))
    });
    let (from, to, cut) = pair
        .or_else(|| {
            let wants_in = f.alignment == "start-black" || f.alignment != "end-black";
            let b = lane.clips.iter().position(|y| inside(y.start)).filter(|_| wants_in);
            b.map(|b| (None, Some(b), lane.clips[b].start))
        })
        .or_else(|| {
            let a = lane.clips.iter().position(|x| inside(x.end()))?;
            Some((Some(a), None, lane.clips[a].end()))
        })?;
    let kind = transition_kind(&f.name, audio, warnings);
    let kind = match (kind, audio) {
        (TransitionKind::CrossDissolve | TransitionKind::DipToBlack, true) => TransitionKind::ConstantPower,
        (k, _) => k,
    };
    Some(Fade {
        kind,
        from,
        to,
        frames: end - start,
        before: cut - start,
    })
}
