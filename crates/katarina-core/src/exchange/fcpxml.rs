//! FCPXML 1.10(FilmCraft `crates/interchange/src/fcpxml.rs`).
//!
//! 트랙 모델과 자석 타임라인의 대응(FilmCraft와 같다):
//! - V1이 주 스토리라인(`spine`)이다: 클립, 빈 곳의 `gap`, 전환. 다른 트랙의 클립은 그 시작을 덮는 주 요소에 붙은
//!   연결 클립이다(V2는 `lane="1"`, A1은 `lane="-1"`). 부모 안의 위치는 부모의 지역 시간(`start` + 거리)이다.
//! - 같은 번호 오디오 트랙에 같은 자리·같은 원본으로 연결된 소리가 있으면 영상 클립 하나로 쓰고(그림과 소리 모두),
//!   아니면 `srcEnable="video"`·`"audio"`로 나눈다.
//! - 시간은 정확한 분수(`1001/30000s`)다. 속도·역방향·프레임 고정은 두 점의 `timeMap`이다.
//! - 전환은 주 스토리라인의 것만 쓴다. 시퀀스 마커는 그 자리를 덮는 주 요소에 둔다.
//!
//! 읽을 때는 `asset-clip`·`video`·`audio`·`gap`·`transition`과 연결 클립을 받고, 복합 클립·동기화 클립·멀티캠·
//! 타이틀·생성기는 알리고 뺀다.

use std::collections::HashMap;
use std::path::Path;

use katarina_i18n::{t, tf};

use super::xml::{Element, Writer, parse};
use super::{
    Fade, Item, Lane, MAX_LANES, Mark, Media, Timeline, kind_of, parse_rational, path_to_url, rational,
    transition_kind, transition_name, url_to_path,
};
use crate::label::Label;
use crate::model::MediaKind;
use crate::time::{FrameRate, Tick};

/// 주 스토리라인 요소 하나.
struct Primary {
    /// 시퀀스 프레임 구간.
    start: i64,
    end: i64,
    /// 시작에서의 지역 시간.
    local: Tick,
    tag: &'static str,
    attrs: Vec<(&'static str, String)>,
    /// 안에 쓸 것: (태그, 속성, 자식들).
    children: Vec<Child>,
}

enum Child {
    Clip(&'static str, Vec<(&'static str, String)>, Vec<Child>),
    TimeMap([(Tick, Tick); 2]),
    Marker(Vec<(&'static str, String)>),
}

fn write_child(w: &mut Writer, c: &Child) {
    match c {
        Child::Clip(tag, attrs, children) if children.is_empty() => w.empty(tag, attrs),
        Child::Clip(tag, attrs, children) => {
            w.open(tag, attrs);
            for c in children {
                write_child(w, c);
            }
            w.close();
        }
        Child::TimeMap(points) => {
            w.open("timeMap", &[]);
            for (time, value) in points {
                w.empty(
                    "timept",
                    &[
                        ("time", rational(*time)),
                        ("value", rational(*value)),
                        ("interp", "linear".into()),
                    ],
                );
            }
            w.close();
        }
        Child::Marker(attrs) => w.empty("marker", attrs),
    }
}

fn audio_rate(rate: u32) -> String {
    match rate {
        32_000 => "32k".into(),
        44_100 => "44.1k".into(),
        48_000 => "48k".into(),
        88_200 => "88.2k".into(),
        96_000 => "96k".into(),
        176_400 => "176.4k".into(),
        192_000 => "192k".into(),
        other => format!("{}k", f64::from(other) / 1000.0),
    }
}

fn read_audio_rate(text: &str) -> Option<u32> {
    let k = text.trim().strip_suffix('k')?.parse::<f64>().ok()?;
    Some((k * 1000.0).round() as u32)
}

pub(super) fn write(t: &Timeline) -> String {
    let rate = t.rate;
    let tick = |f: i64| rate.frame_to_tick(f);
    // 자원: 시퀀스 형식, 파일마다 형식과 자산.
    let mut formats: Vec<(FrameRate, u32, u32)> = vec![(rate, t.width, t.height)];
    let format_id = |formats: &mut Vec<(FrameRate, u32, u32)>, key: (FrameRate, u32, u32)| {
        let i = formats.iter().position(|f| *f == key).unwrap_or_else(|| {
            formats.push(key);
            formats.len() - 1
        });
        format!("r{}", i + 1)
    };
    let media_formats: Vec<Option<String>> = t
        .media
        .iter()
        .map(|m| m.picture.map(|(w, h)| format_id(&mut formats, (m.rate, w, h))))
        .collect();
    let asset_id = |i: usize| format!("a{}", i + 1);
    let mut effects: Vec<&'static str> = Vec::new();

    // 같은 번호 오디오 트랙의 짝 소리.
    let pair = |vi: usize, c: &Item| -> Option<usize> {
        let lane = t.audio.get(vi)?;
        lane.clips.iter().position(|a| {
            a.link.is_some()
                && a.link == c.link
                && (a.media, a.start, a.frames, a.source_in, a.speed, a.enabled)
                    == (c.media, c.start, c.frames, c.source_in, c.speed, c.enabled)
                && a.channel.is_none()
        })
    };
    let mut merged: Vec<Vec<bool>> = t.audio.iter().map(|l| vec![false; l.clips.len()]).collect();
    for (vi, lane) in t.video.iter().enumerate() {
        for c in &lane.clips {
            if let Some(a) = pair(vi, c) {
                merged[vi][a] = true;
            }
        }
    }

    // 클립 요소의 (속성, 자식들).
    let clip_el =
        |c: &Item, kind: Kind, offset: Tick, lane: Option<i32>| -> (Vec<(&'static str, String)>, Vec<Child>) {
            let media = &t.media[c.media];
            let local = c.source_in;
            let mut attrs = vec![
                ("ref", asset_id(c.media)),
                ("name", c.name.clone()),
                ("offset", rational(offset)),
                ("start", rational(local)),
                ("duration", rational(tick(c.frames))),
            ];
            if let Some(lane) = lane {
                attrs.insert(1, ("lane", lane.to_string()));
            }
            match kind {
                Kind::Video if media.sound.is_some() => attrs.push(("srcEnable", "video".into())),
                Kind::Audio if media.picture.is_some() => attrs.push(("srcEnable", "audio".into())),
                _ => {}
            }
            if !c.enabled {
                attrs.push(("enabled", "0".into()));
            }
            let mut children = Vec::new();
            if c.speed != 1.0 {
                let span = c.source_length(rate);
                let (a, b) = if c.speed == 0.0 {
                    (local, local)
                } else if c.speed < 0.0 {
                    (Tick(local.0 + span.0), local)
                } else {
                    (local, Tick(local.0 + span.0))
                };
                children.push(Child::TimeMap([(local, a), (Tick(local.0 + tick(c.frames).0), b)]));
            }
            (attrs, children)
        };

    // 주 스토리라인: V1의 클립과 빈 곳.
    let mut spine: Vec<Primary> = Vec::new();
    let mut transitions: Vec<(usize, &super::Fade)> = Vec::new();
    let gap = |a: i64, b: i64| Primary {
        start: a,
        end: b,
        local: tick(a),
        tag: "gap",
        attrs: vec![
            ("name", "Gap".into()),
            ("offset", rational(tick(a))),
            ("start", rational(tick(a))),
            ("duration", rational(tick(b - a))),
        ],
        children: Vec::new(),
    };
    let mut at = 0;
    if let Some(v1) = t.video.first() {
        for (i, c) in v1.clips.iter().enumerate() {
            if c.start > at {
                spine.push(gap(at, c.start));
            }
            for f in v1.fades.iter().filter(|f| f.to == Some(i)) {
                transitions.push((spine.len(), f));
            }
            let (mut attrs, children) = clip_el(c, Kind::Video, tick(c.start), None);
            if pair(0, c).is_some() {
                attrs.retain(|(k, _)| *k != "srcEnable");
            }
            spine.push(Primary {
                start: c.start,
                end: c.end(),
                local: c.source_in,
                tag: "asset-clip",
                attrs,
                children,
            });
            for f in v1.fades.iter().filter(|f| f.from == Some(i) && f.to.is_none()) {
                transitions.push((spine.len(), f));
            }
            at = c.end();
        }
    }
    let last = t
        .video
        .iter()
        .skip(1)
        .chain(&t.audio)
        .flat_map(|l| &l.clips)
        .map(Item::end)
        .chain(t.markers.iter().map(|m| m.at + 1))
        .max()
        .unwrap_or(0);
    if last > at {
        spine.push(gap(at, last));
    }
    // 연결 클립.
    let anchor = |spine: &[Primary], frame: i64| spine.iter().position(|p| p.start <= frame && frame < p.end);
    for (vi, lane) in t.video.iter().enumerate().skip(1) {
        for c in &lane.clips {
            let Some(p) = anchor(&spine, c.start) else { continue };
            let offset = Tick(spine[p].local.0 + tick(c.start - spine[p].start).0);
            let (mut attrs, children) = clip_el(c, Kind::Video, offset, Some(vi as i32));
            if pair(vi, c).is_some() {
                attrs.retain(|(k, _)| *k != "srcEnable");
            }
            spine[p].children.push(Child::Clip("asset-clip", attrs, children));
        }
    }
    for (ai, lane) in t.audio.iter().enumerate() {
        for (i, c) in lane.clips.iter().enumerate() {
            if merged[ai][i] {
                continue;
            }
            let Some(p) = anchor(&spine, c.start) else { continue };
            let offset = Tick(spine[p].local.0 + tick(c.start - spine[p].start).0);
            let (attrs, children) = clip_el(c, Kind::Audio, offset, Some(-(ai as i32) - 1));
            spine[p].children.push(Child::Clip("asset-clip", attrs, children));
        }
    }
    for m in &t.markers {
        let Some(p) = anchor(&spine, m.at) else { continue };
        let start = Tick(spine[p].local.0 + tick(m.at - spine[p].start).0);
        let mut attrs = vec![
            ("start", rational(start)),
            ("duration", rational(tick(m.len.max(1)))),
            ("value", m.name.clone()),
        ];
        if !m.comment.is_empty() {
            attrs.push(("note", m.comment.clone()));
        }
        spine[p].children.push(Child::Marker(attrs));
    }

    let mut w = Writer::new("fcpxml");
    w.open("fcpxml", &[("version", "1.10".into())]);
    w.open("resources", &[]);
    for (i, (r, width, height)) in formats.iter().enumerate() {
        w.empty(
            "format",
            &[
                ("id", format!("r{}", i + 1)),
                ("frameDuration", rational(r.frame_to_tick(1))),
                ("width", width.to_string()),
                ("height", height.to_string()),
            ],
        );
    }
    for (i, m) in t.media.iter().enumerate() {
        let mut attrs = vec![
            ("id", asset_id(i)),
            ("name", m.name.clone()),
            ("start", "0s".into()),
            (
                "duration",
                rational(if m.kind == MediaKind::Still { Tick(0) } else { m.length }),
            ),
            ("hasVideo", u8::from(m.picture.is_some()).to_string()),
            ("hasAudio", u8::from(m.sound.is_some()).to_string()),
        ];
        if let Some(f) = &media_formats[i] {
            attrs.push(("format", f.clone()));
        }
        if let Some((sample_rate, channels)) = m.sound {
            attrs.push(("audioSources", "1".into()));
            attrs.push(("audioChannels", channels.to_string()));
            attrs.push(("audioRate", sample_rate.to_string()));
        }
        w.open("asset", &attrs);
        w.empty(
            "media-rep",
            &[("kind", "original-media".into()), ("src", path_to_url(&m.path, false))],
        );
        w.close();
    }
    let v1_fades: Vec<&super::Fade> = transitions.iter().map(|(_, f)| *f).collect();
    for f in &v1_fades {
        let name = transition_name(f.kind);
        if !effects.contains(&name) {
            effects.push(name);
        }
    }
    for (i, name) in effects.iter().enumerate() {
        w.empty(
            "effect",
            &[
                ("id", format!("e{}", i + 1)),
                ("name", (*name).into()),
                (
                    "uid",
                    format!("katarina.{}", name.to_ascii_lowercase().replace(' ', "_")),
                ),
            ],
        );
    }
    w.close();
    w.open("library", &[]);
    w.open("event", &[("name", t.name.clone())]);
    w.open("project", &[("name", t.name.clone())]);
    let end = spine.last().map_or(0, |p| p.end);
    w.open(
        "sequence",
        &[
            ("format", "r1".into()),
            ("duration", rational(tick(end))),
            ("tcStart", "0s".into()),
            ("tcFormat", "NDF".into()),
            ("audioLayout", "stereo".into()),
            ("audioRate", audio_rate(t.sample_rate)),
        ],
    );
    w.open("spine", &[]);
    let v1 = t.video.first();
    let mut next = 0;
    let write_transitions = |w: &mut Writer, upto: usize, next: &mut usize| {
        while *next < transitions.len() && transitions[*next].0 <= upto {
            let f = transitions[*next].1;
            let lane = v1.expect("transitions come from V1");
            let cut = match (f.from, f.to) {
                (Some(a), _) => lane.clips[a].end(),
                (None, Some(b)) => lane.clips[b].start,
                (None, None) => 0,
            };
            let name = transition_name(f.kind);
            let e = effects.iter().position(|n| *n == name).expect("listed above") + 1;
            w.open(
                "transition",
                &[
                    ("name", name.into()),
                    ("offset", rational(tick(cut - f.before))),
                    ("duration", rational(tick(f.frames))),
                ],
            );
            w.empty("filter-video", &[("ref", format!("e{e}")), ("name", name.into())]);
            w.close();
            *next += 1;
        }
    };
    for (i, p) in spine.into_iter().enumerate() {
        write_transitions(&mut w, i, &mut next);
        write_child(&mut w, &Child::Clip(p.tag, p.attrs, p.children));
    }
    write_transitions(&mut w, usize::MAX, &mut next);
    w.finish()
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Video,
    Audio,
}

/// 읽은 자산.
struct Asset {
    media: usize,
    /// 파일 시각의 시작(타임코드).
    start: Tick,
    picture: bool,
    sound: bool,
}

struct Reader<'a> {
    rate: FrameRate,
    formats: HashMap<&'a str, (FrameRate, u32, u32)>,
    assets: HashMap<&'a str, Option<Asset>>,
    effects: HashMap<&'a str, &'a str>,
    out: Timeline,
    unsupported: usize,
    /// [`MAX_LANES`]를 넘는 레인의 클립이 있었다.
    beyond: bool,
    links: u32,
    /// 주 스토리라인의 (시작, 끝, V1 클립 번호)와 전환 (요소 순서 자리, 요소).
    primary: Vec<(i64, i64, Option<usize>)>,
}

pub(super) fn read(text: &str, base: &Path, warnings: &mut Vec<String>) -> Result<Timeline, String> {
    let doc = parse(text)?;
    if doc.name != "fcpxml" {
        return Err(t!("FCPXML이 아닙니다.").into());
    }
    let project = find(&doc, "project").ok_or(t!("FCPXML에 프로젝트가 없습니다."))?;
    let seq = project
        .child("sequence")
        .ok_or(t!("FCPXML 프로젝트에 시퀀스가 없습니다."))?;
    let resources = doc.child("resources");
    let mut formats = HashMap::new();
    for f in resources.into_iter().flat_map(|r| r.all("format")) {
        let Some(id) = f.attr("id") else { continue };
        let rate = f
            .attr("frameDuration")
            .and_then(parse_rational)
            .filter(|t| t.0 > 0)
            .and_then(|t| super::rate_from_f64(crate::time::TICKS_PER_SECOND as f64 / t.0 as f64));
        let size = |k: &str| f.attr(k).and_then(|v| v.parse::<u32>().ok());
        formats.insert(
            id,
            (
                rate.unwrap_or_else(|| FrameRate::new(30, 1).expect("valid")),
                size("width").unwrap_or(1920),
                size("height").unwrap_or(1080),
            ),
        );
    }
    let (rate, width, height) = seq.attr("format").and_then(|f| formats.get(f).copied()).unwrap_or((
        FrameRate::new(30, 1).expect("valid"),
        1920,
        1080,
    ));
    let mut r = Reader {
        rate,
        formats,
        assets: HashMap::new(),
        effects: HashMap::new(),
        out: Timeline {
            name: project.attr("name").unwrap_or("").to_string(),
            rate,
            width,
            height,
            sample_rate: seq.attr("audioRate").and_then(read_audio_rate).unwrap_or(48_000),
            media: Vec::new(),
            video: Vec::new(),
            audio: Vec::new(),
            markers: Vec::new(),
        },
        unsupported: 0,
        beyond: false,
        links: 0,
        primary: Vec::new(),
    };
    for e in resources.into_iter().flat_map(|r| r.all("effect")) {
        if let (Some(id), Some(name)) = (e.attr("id"), e.attr("name")) {
            r.effects.insert(id, name);
        }
    }
    for a in resources.into_iter().flat_map(|r| r.all("asset")) {
        let Some(id) = a.attr("id") else { continue };
        let asset = r.asset(a, base);
        r.assets.insert(id, asset);
    }
    let tc_start = seq.attr("tcStart").and_then(parse_rational).unwrap_or(Tick(0));
    let spine = seq.child("spine").ok_or(t!("FCPXML 시퀀스에 스토리라인이 없습니다."))?;
    let mut transitions: Vec<&Element> = Vec::new();
    let mut transition_at: Vec<usize> = Vec::new();
    // 자리(`offset`)가 없는 요소는 앞 요소 뒤에 잇는다.
    let mut pos = 0;
    for el in &spine.children {
        if el.name == "transition" {
            transitions.push(el);
            transition_at.push(r.primary.len());
            continue;
        }
        let at = el
            .attr("offset")
            .and_then(parse_rational)
            .map_or(pos, |o| r.frames(Tick(o.0 - tc_start.0)));
        let (end, clip) = r.element(el, at, 0, true, warnings);
        r.primary.push((at, end, clip));
        pos = end;
    }
    // 주 스토리라인의 전환: 앞뒤 요소의 V1 클립 사이.
    for (el, pos) in transitions.into_iter().zip(transition_at) {
        let offset = el.attr("offset").and_then(parse_rational).unwrap_or(Tick(0));
        let start = r.frames(Tick(offset.0 - tc_start.0));
        let frames = el.attr("duration").and_then(parse_rational).map_or(0, |d| r.frames(d));
        let prev = pos.checked_sub(1).and_then(|i| r.primary.get(i)).copied();
        let next = r.primary.get(pos).copied();
        let from = prev.and_then(|p| p.2);
        let to = next.and_then(|n| n.2);
        let cut = match (to, from) {
            (Some(_), _) => next.map_or(start, |n| n.0),
            (None, Some(_)) => prev.map_or(start, |p| p.1),
            (None, None) => continue,
        };
        let name = el
            .child("filter-video")
            .and_then(|f| {
                f.attr("ref")
                    .and_then(|id| r.effects.get(id).copied())
                    .or_else(|| f.attr("name"))
            })
            .or_else(|| el.attr("name"))
            .unwrap_or("Cross Dissolve");
        let kind = transition_kind(name, false, warnings);
        if let Some(lane) = r.out.video.first_mut() {
            lane.fades.push(Fade {
                kind,
                from,
                to,
                frames,
                before: cut - start,
            });
        }
    }
    if r.beyond {
        warnings.push(tf!("레인 {n}개를 넘는 연결 클립은 가져오지 않았습니다.", n = MAX_LANES));
    }
    if r.unsupported > 0 {
        warnings.push(tf!(
            "파일 클립이 아닌 것(복합·동기화 클립, 멀티캠, 타이틀, 생성기) {n}개는 가져오지 않았습니다.",
            n = r.unsupported
        ));
    }
    Ok(r.out)
}

/// 깊이 우선으로 처음 만나는 `name` 요소.
fn find<'a>(e: &'a Element, name: &str) -> Option<&'a Element> {
    if e.name == name {
        return Some(e);
    }
    e.children.iter().find_map(|c| find(c, name))
}

impl<'a> Reader<'a> {
    fn frames(&self, t: Tick) -> i64 {
        self.rate.tick_to_frame(Tick(t.0 + self.rate.frame_to_tick(1).0 / 2))
    }

    fn asset(&mut self, a: &'a Element, base: &Path) -> Option<Asset> {
        let src = a
            .child("media-rep")
            .and_then(|m| m.attr("src"))
            .or_else(|| a.attr("src"))
            .filter(|s| !s.is_empty())?;
        let path = url_to_path(src, base);
        let picture = a.attr("hasVideo") == Some("1");
        let sound = a.attr("hasAudio") == Some("1");
        let format = a.attr("format").and_then(|f| self.formats.get(f).copied());
        let media = match self.out.media.iter().position(|m| m.path == path) {
            Some(i) => i,
            None => {
                self.out.media.push(Media {
                    name: a
                        .attr("name")
                        .filter(|n| !n.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| path.file_name().unwrap_or_default().to_string_lossy().into_owned()),
                    kind: kind_of(&path, picture, sound),
                    rate: format.map_or(self.rate, |f| f.0),
                    length: a.attr("duration").and_then(parse_rational).unwrap_or(Tick(0)),
                    picture: picture.then(|| format.map_or((self.out.width, self.out.height), |f| (f.1, f.2))),
                    sound: sound.then(|| {
                        (
                            a.attr("audioRate")
                                .and_then(|r| r.parse::<u32>().ok().or_else(|| read_audio_rate(r)))
                                .unwrap_or(48_000),
                            a.attr("audioChannels")
                                .and_then(|c| c.parse::<u16>().ok())
                                .unwrap_or(2)
                                .clamp(1, 32),
                        )
                    }),
                    path,
                });
                self.out.media.len() - 1
            }
        };
        Some(Asset {
            media,
            start: a.attr("start").and_then(parse_rational).unwrap_or(Tick(0)),
            picture,
            sound,
        })
    }

    /// 트랙 `n`(없으면 만든다). [`MAX_LANES`]를 넘는 트랙은 없다.
    fn lane(&mut self, audio: bool, n: usize) -> Option<&mut Lane> {
        if n >= MAX_LANES {
            self.beyond = true;
            return None;
        }
        let lanes = if audio {
            &mut self.out.audio
        } else {
            &mut self.out.video
        };
        while lanes.len() <= n {
            lanes.push(Lane::default());
        }
        lanes.get_mut(n)
    }

    /// 요소 하나를 `at`(시퀀스 프레임)에 놓는다: (끝, V1에 놓은 클립 번호). `lane`은 요소가 있는 레인(0이면 주
    /// 스토리라인).
    fn element(
        &mut self,
        el: &'a Element,
        at: i64,
        lane: i32,
        primary: bool,
        warnings: &mut Vec<String>,
    ) -> (i64, Option<usize>) {
        let duration = el.attr("duration").and_then(parse_rational).unwrap_or(Tick(0));
        let frames = self.frames(duration);
        let local = el.attr("start").and_then(parse_rational).unwrap_or(Tick(0));
        let mut placed = None;
        match el.name.as_str() {
            "gap" => {}
            "asset-clip" | "video" | "audio" => {
                let asset = el.attr("ref").and_then(|r| self.assets.get(r)).and_then(Option::as_ref);
                let Some(asset) = asset else {
                    self.unsupported += 1;
                    return (at + frames, None);
                };
                let (media, origin, has_picture, has_sound) = (asset.media, asset.start, asset.picture, asset.sound);
                let src = el.attr("srcEnable").unwrap_or("all");
                let want_video = has_picture && src != "audio" && el.name != "audio" && lane >= 0;
                let want_audio = has_sound && src != "video" && el.name != "video";
                let (source_in, speed) = match el.child("timeMap") {
                    Some(map) => {
                        let points: Vec<(Tick, Tick)> = map
                            .all("timept")
                            .filter_map(|p| Some((parse_rational(p.attr("time")?)?, parse_rational(p.attr("value")?)?)))
                            .collect();
                        match points.as_slice() {
                            [(t0, v0), .., (t1, v1)] if t1.0 > t0.0 => {
                                let speed = (v1.0 - v0.0) as f64 / (t1.0 - t0.0) as f64;
                                if points.len() > 2 {
                                    warnings.push(t!("가변 속도(timeMap 여러 점)는 고른 속도로 가져왔습니다.").into());
                                }
                                (Tick(v0.0.min(v1.0) - origin.0), speed)
                            }
                            _ => (Tick(local.0 - origin.0), 1.0),
                        }
                    }
                    None => (Tick(local.0 - origin.0), 1.0),
                };
                let name = el.attr("name").unwrap_or("").to_string();
                let enabled = el.attr("enabled") != Some("0");
                let link = (want_video && want_audio).then(|| {
                    self.links += 1;
                    self.links
                });
                let item = Item {
                    media,
                    name,
                    start: at,
                    frames,
                    source_in: Tick(source_in.0.max(0)),
                    speed,
                    enabled,
                    link,
                    channel: None,
                    gain: None,
                };
                if want_video && let Some(l) = self.lane(false, lane.max(0) as usize) {
                    l.clips.push(item.clone());
                    if primary {
                        placed = Some(l.clips.len() - 1);
                    }
                }
                let n = if lane < 0 {
                    lane.unsigned_abs() as usize - 1
                } else {
                    lane as usize
                };
                if want_audio && let Some(l) = self.lane(true, n) {
                    l.clips.push(item);
                }
            }
            _ => {
                self.unsupported += 1;
                return (at + frames, None);
            }
        }
        // 붙은 것들: 연결 클립과 마커. 부모 안의 위치는 지역 시간 `start`부터의 거리다.
        for child in &el.children {
            let child_at = |offset: Tick| at + self.frames(Tick(offset.0 - local.0));
            match child.name.as_str() {
                "marker" | "chapter-marker" if primary => {
                    let start = child.attr("start").and_then(parse_rational).unwrap_or(local);
                    let len = child
                        .attr("duration")
                        .and_then(parse_rational)
                        .map_or(0, |d| self.frames(d));
                    self.out.markers.push(Mark {
                        at: child_at(start),
                        len: if len > 1 { len } else { 0 },
                        name: child.attr("value").unwrap_or("").to_string(),
                        comment: child.attr("note").unwrap_or("").to_string(),
                        color: Label::Green,
                    });
                }
                "asset-clip" | "video" | "audio" | "clip" | "ref-clip" | "sync-clip" | "mc-clip" | "title" | "gap"
                | "spine" => {
                    let Some(l) = child
                        .attr("lane")
                        .and_then(|l| l.parse::<i32>().ok())
                        .filter(|&l| l != 0)
                    else {
                        continue;
                    };
                    // 연결 클립 안의 연결 클립은 부모 레인 위로(FilmCraft와 같다).
                    let n = if lane > 0 && l > 0 { lane.saturating_add(l) } else { l };
                    let offset = child.attr("offset").and_then(parse_rational).unwrap_or(local);
                    if child.name != "spine" {
                        self.element(child, child_at(offset), n, false, warnings);
                        continue;
                    }
                    // 보조 스토리라인: 안의 위치는 그 스토리라인의 지역 시간이다(첫 요소가 스토리라인의 자리).
                    let first = child
                        .children
                        .iter()
                        .filter(|x| x.name != "transition")
                        .find_map(|x| x.attr("offset").and_then(parse_rational))
                        .unwrap_or(Tick(0));
                    let origin = child_at(offset);
                    let mut pos = origin;
                    for x in child.children.iter().filter(|x| x.name != "transition") {
                        let at = x
                            .attr("offset")
                            .and_then(parse_rational)
                            .map_or(pos, |o| origin + self.frames(Tick(o.0 - first.0)));
                        pos = self.element(x, at, n, false, warnings).0;
                    }
                    if child.children.iter().any(|x| x.name == "transition") {
                        warnings.push(t!("보조 스토리라인의 전환은 가져오지 않았습니다.").into());
                    }
                }
                _ => {}
            }
        }
        (at + frames, placed)
    }
}
