//! OpenTimelineIO JSON(`.otio`, FilmCraft `crates/interchange/src/otio.rs`).
//!
//! `Timeline.1` ▸ `Stack.1`(시퀀스 마커) ▸ `Track.1`(V1… 다음 A1…) ▸ `Gap.1`·`Clip.2`·`Transition.1`. 시간은
//! 시퀀스 레이트의 프레임(`rate`는 29.97002997… 같은 실수)으로 쓰고, 읽을 때는 레이트를 분수로 되돌린다. 클립의
//! 원본 시각은 `ExternalReference.1`의 `available_range` 시작부터 센다. 속도는 `LinearTimeWarp.1`, 프레임 고정은
//! `FreezeFrame.1`이다. OTIO에 자리가 없는 것(연결, 오디오 채널, 트랙 잠금, 시퀀스 크기와 샘플 레이트)은
//! `metadata.katarina`에 둔다. 읽을 때는 `Clip.1`·`Marker.1`·`SerializableCollection.1`도 받는다.

use std::path::Path;

use katarina_i18n::{t, tf};
use serde_json::{Value, json};

use super::{
    Fade, Item, Lane, Mark, Media, Timeline, clamp_ticks, color_word, kind_of, label_of, path_to_url, rate_from_f64,
    transition_kind, transition_name, url_to_path,
};
use crate::time::{FrameRate, TICKS_PER_SECOND, Tick};
use crate::timeline::TransitionKind;

fn rt(value: f64, rate: FrameRate) -> Value {
    json!({"OTIO_SCHEMA": "RationalTime.1", "rate": rate.as_f64(), "value": value})
}

fn range(start: f64, duration: f64, rate: FrameRate) -> Value {
    json!({"OTIO_SCHEMA": "TimeRange.1", "start_time": rt(start, rate), "duration": rt(duration, rate)})
}

/// 틱을 `rate`의 프레임 수(소수)로.
fn frames_of(t: Tick, rate: FrameRate) -> f64 {
    t.0 as f64 * rate.as_f64() / TICKS_PER_SECOND as f64
}

pub(super) fn write(t: &Timeline) -> String {
    let rate = t.rate;
    let mut tracks = Vec::new();
    for (lanes, kind, letter) in [(&t.video, "Video", "V"), (&t.audio, "Audio", "A")] {
        for (n, lane) in lanes.iter().enumerate() {
            tracks.push(track(t, lane, kind, &format!("{letter}{}", n + 1)));
        }
    }
    let markers: Vec<Value> = t
        .markers
        .iter()
        .map(|m| {
            json!({
                "OTIO_SCHEMA": "Marker.2",
                "metadata": {},
                "name": m.name,
                "color": color_word(m.color),
                "marked_range": range(m.at as f64, m.len as f64, rate),
                "comment": m.comment,
            })
        })
        .collect();
    let doc = json!({
        "OTIO_SCHEMA": "Timeline.1",
        "metadata": {"katarina": {"width": t.width, "height": t.height, "sample_rate": t.sample_rate}},
        "name": t.name,
        "global_start_time": rt(0.0, rate),
        "tracks": {
            "OTIO_SCHEMA": "Stack.1",
            "metadata": {},
            "name": "tracks",
            "source_range": null,
            "effects": [],
            "markers": markers,
            "enabled": true,
            "children": tracks,
        },
    });
    serde_json::to_string_pretty(&doc).expect("a JSON value") + "\n"
}

fn gap(frames: i64, rate: FrameRate) -> Value {
    json!({
        "OTIO_SCHEMA": "Gap.1",
        "metadata": {},
        "name": "",
        "source_range": range(0.0, frames as f64, rate),
        "effects": [],
        "markers": [],
        "enabled": true,
    })
}

fn track(t: &Timeline, lane: &Lane, kind: &str, name: &str) -> Value {
    let rate = t.rate;
    let mut children = Vec::new();
    let mut at = 0;
    for (i, c) in lane.clips.iter().enumerate() {
        // 이 클립으로 들어오는 전환(앞 클립에서든 검정에서든)은 클립 앞에 둔다.
        if let Some(f) = lane.fades.iter().find(|f| f.to == Some(i)) {
            if c.start > at {
                children.push(gap(c.start - at, rate));
            }
            at = c.start;
            children.push(transition(f, rate));
        }
        if c.start > at {
            children.push(gap(c.start - at, rate));
        }
        children.push(clip(t, c));
        at = c.end();
        if let Some(f) = lane.fades.iter().find(|f| f.from == Some(i) && f.to.is_none()) {
            children.push(transition(f, rate));
        }
    }
    json!({
        "OTIO_SCHEMA": "Track.1",
        "metadata": {"katarina": {"locked": lane.locked}},
        "name": name,
        "source_range": null,
        "effects": [],
        "markers": [],
        "enabled": lane.enabled,
        "children": children,
        "kind": kind,
    })
}

fn transition(f: &Fade, rate: FrameRate) -> Value {
    let dissolve = matches!(f.kind, TransitionKind::CrossDissolve | TransitionKind::ConstantPower);
    json!({
        "OTIO_SCHEMA": "Transition.1",
        "metadata": {"katarina": {"name": transition_name(f.kind)}},
        "name": transition_name(f.kind),
        "transition_type": if dissolve { "SMPTE_Dissolve" } else { "Custom_Transition" },
        "in_offset": rt(f.before as f64, rate),
        "out_offset": rt((f.frames - f.before) as f64, rate),
    })
}

fn clip(t: &Timeline, c: &Item) -> Value {
    let rate = t.rate;
    let media = &t.media[c.media];
    let mut effects = Vec::new();
    if c.speed == 0.0 {
        effects.push(json!({"OTIO_SCHEMA": "FreezeFrame.1", "metadata": {}, "name": "", "effect_name": "FreezeFrame", "time_scalar": 0.0}));
    } else if c.speed != 1.0 {
        effects.push(json!({"OTIO_SCHEMA": "LinearTimeWarp.1", "metadata": {}, "name": "", "effect_name": "LinearTimeWarp", "time_scalar": c.speed}));
    }
    let reference = json!({
        "OTIO_SCHEMA": "ExternalReference.1",
        "metadata": {},
        "name": media.name,
        "available_range": range(0.0, frames_of(media.length, media.rate), media.rate),
        "available_image_bounds": null,
        "target_url": path_to_url(&media.path, false),
    });
    let mut extra = serde_json::Map::new();
    if let Some(link) = c.link {
        extra.insert("link".into(), json!(link));
    }
    if let Some(channel) = c.channel {
        extra.insert("channel".into(), json!(channel));
    }
    json!({
        "OTIO_SCHEMA": "Clip.2",
        "metadata": if extra.is_empty() { json!({}) } else { json!({"katarina": extra}) },
        "name": c.name,
        "source_range": range(frames_of(c.source_in, rate), c.frames as f64, rate),
        "effects": effects,
        "markers": [],
        "enabled": c.enabled,
        "media_references": {"DEFAULT_MEDIA": reference},
        "active_media_reference_key": "DEFAULT_MEDIA",
    })
}

fn schema(v: &Value) -> &str {
    let s = v.get("OTIO_SCHEMA").and_then(Value::as_str).unwrap_or("");
    s.split('.').next().unwrap_or(s)
}

/// `RationalTime`의 (값, 레이트).
fn read_rt(v: &Value) -> Option<(f64, f64)> {
    let value = v.get("value")?.as_f64()?;
    let rate = v.get("rate")?.as_f64()?;
    (value.is_finite() && rate.is_finite() && rate > 0.0).then_some((value, rate))
}

fn ticks(v: &Value) -> Option<Tick> {
    let (value, rate) = read_rt(v)?;
    Some(clamp_ticks((value / rate * TICKS_PER_SECOND as f64).round() as i128))
}

/// `TimeRange`의 (시작, 길이) 틱.
fn read_range(v: &Value) -> Option<(Tick, Tick)> {
    Some((ticks(v.get("start_time")?)?, ticks(v.get("duration")?)?))
}

pub(super) fn read(text: &str, base: &Path, warnings: &mut Vec<String>) -> Result<Timeline, String> {
    let doc: Value = serde_json::from_str(text).map_err(|e| tf!("OTIO 파일을 읽지 못했습니다: {e}", e))?;
    let timeline = match schema(&doc) {
        "Timeline" => &doc,
        "SerializableCollection" => {
            let found = doc
                .get("children")
                .and_then(Value::as_array)
                .and_then(|c| c.iter().find(|x| schema(x) == "Timeline"))
                .ok_or(t!("OTIO 묶음에 타임라인이 없습니다."))?;
            if doc["children"]
                .as_array()
                .is_some_and(|c| c.iter().filter(|x| schema(x) == "Timeline").count() > 1)
            {
                warnings.push(t!("OTIO 묶음의 첫 타임라인만 가져왔습니다.").into());
            }
            found
        }
        _ => return Err(t!("OTIO 타임라인이 아닙니다.").into()),
    };
    let stack = timeline.get("tracks").ok_or(t!("OTIO 타임라인에 트랙이 없습니다."))?;
    let tracks = stack
        .get("children")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    // 레이트: 시작 시각의 것, 없으면 첫 클립의 것.
    let first_rate = || {
        tracks
            .iter()
            .flat_map(|t| t.get("children").and_then(Value::as_array).into_iter().flatten())
            .find_map(|c| c.get("source_range").and_then(|r| r.get("duration")).and_then(read_rt))
            .map(|(_, r)| r)
    };
    let rate = timeline
        .get("global_start_time")
        .and_then(read_rt)
        .map(|(_, r)| r)
        .or_else(first_rate)
        .and_then(rate_from_f64)
        .unwrap_or_else(|| FrameRate::new(24, 1).expect("valid"));
    let meta = &timeline["metadata"]["katarina"];
    let number = |key: &str, default: u64| meta.get(key).and_then(Value::as_u64).unwrap_or(default) as u32;
    let mut out = Timeline {
        name: timeline.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
        rate,
        width: number("width", 1920),
        height: number("height", 1080),
        sample_rate: number("sample_rate", 48_000),
        media: Vec::new(),
        video: Vec::new(),
        audio: Vec::new(),
        markers: Vec::new(),
    };
    let to_frames = |t: Tick| rate.tick_to_frame(Tick(t.0 + rate.frame_to_tick(1).0 / 2));
    for m in stack.get("markers").and_then(Value::as_array).into_iter().flatten() {
        let Some((at, len)) = m.get("marked_range").and_then(read_range) else {
            continue;
        };
        out.markers.push(Mark {
            at: to_frames(at),
            len: to_frames(len),
            name: m.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
            comment: m.get("comment").and_then(Value::as_str).unwrap_or("").to_string(),
            color: label_of(m.get("color").and_then(Value::as_str).unwrap_or("")),
        });
    }
    let (mut unsupported, mut effects) = (0, false);
    for t in &tracks {
        if schema(t) != "Track" {
            unsupported += 1;
            continue;
        }
        let audio = t.get("kind").and_then(Value::as_str) == Some("Audio");
        let mut lane = Lane {
            enabled: t.get("enabled").and_then(Value::as_bool).unwrap_or(true),
            locked: t["metadata"]["katarina"]["locked"].as_bool().unwrap_or(false),
            ..Lane::default()
        };
        let mut at = 0i64;
        // 다음 클립을 기다리는 전환.
        let mut pending: Option<Fade> = None;
        let mut last_clip: Option<usize> = None;
        for c in t.get("children").and_then(Value::as_array).into_iter().flatten() {
            match schema(c) {
                "Transition" => {
                    let inn = c.get("in_offset").and_then(ticks).map_or(0, to_frames).max(0);
                    let outn = c.get("out_offset").and_then(ticks).map_or(0, to_frames).max(0);
                    let name = c["metadata"]["katarina"]["name"]
                        .as_str()
                        .or_else(|| c.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()))
                        .or_else(|| c.get("transition_type").and_then(Value::as_str))
                        .unwrap_or("SMPTE_Dissolve");
                    let fade = Fade {
                        kind: transition_kind(name, audio, warnings),
                        from: last_clip.filter(|&i| lane.clips[i].end() == at),
                        to: None,
                        frames: inn + outn,
                        before: inn,
                    };
                    if let Some(f) = pending.take()
                        && f.from.is_some()
                    {
                        lane.fades.push(f);
                    }
                    pending = Some(fade);
                }
                kind @ ("Gap" | "Clip") => {
                    let Some((src, length)) = c.get("source_range").and_then(read_range).or_else(|| {
                        // 범위가 없는 클립은 파일의 쓸 수 있는 범위 전체다.
                        reference(c).and_then(|r| r.get("available_range")).and_then(read_range)
                    }) else {
                        unsupported += 1;
                        continue;
                    };
                    let frames = to_frames(length);
                    let start = at;
                    at += frames.max(0);
                    let mut placed = None;
                    if kind == "Clip" {
                        match clip_item(c, src, start, frames, audio, &mut out, base) {
                            Ok(item) => {
                                effects |= item.1;
                                lane.clips.push(item.0);
                                placed = Some(lane.clips.len() - 1);
                            }
                            Err(()) => unsupported += 1,
                        }
                    }
                    if let Some(mut f) = pending.take() {
                        f.to = placed;
                        if f.from.is_some() || f.to.is_some() {
                            lane.fades.push(f);
                        }
                    }
                    last_clip = placed;
                }
                _ => {
                    // 트랙 안의 스택(중첩) 따위는 그 길이만큼 비운다.
                    unsupported += 1;
                    if let Some((_, length)) = c.get("source_range").and_then(read_range) {
                        at += to_frames(length).max(0);
                    }
                    last_clip = None;
                }
            }
        }
        if let Some(f) = pending.take()
            && f.from.is_some()
        {
            lane.fades.push(f);
        }
        if audio {
            out.audio.push(lane);
        } else {
            out.video.push(lane);
        }
    }
    if unsupported > 0 {
        warnings.push(tf!(
            "파일이 아닌 클립(생성기, 중첩, 누락된 참조) {unsupported}개는 가져오지 않았습니다.",
            unsupported
        ));
    }
    if effects {
        warnings.push(t!("속도 말고 다른 효과는 가져오지 않았습니다.").into());
    }
    Ok(out)
}

/// 클립이 쓰는 미디어 참조.
fn reference(c: &Value) -> Option<&Value> {
    if let Some(refs) = c.get("media_references").and_then(Value::as_object) {
        let key = c
            .get("active_media_reference_key")
            .and_then(Value::as_str)
            .unwrap_or("DEFAULT_MEDIA");
        return refs.get(key).or_else(|| refs.values().next());
    }
    c.get("media_reference")
}

/// 클립 하나: (클립, 속도 말고 다른 효과가 있었는지). 파일 참조가 아니면 `Err`.
fn clip_item(
    c: &Value,
    src: Tick,
    start: i64,
    frames: i64,
    audio: bool,
    out: &mut Timeline,
    base: &Path,
) -> Result<(Item, bool), ()> {
    let r = reference(c).ok_or(())?;
    if schema(r) != "ExternalReference" {
        return Err(());
    }
    let url = r
        .get("target_url")
        .and_then(Value::as_str)
        .filter(|u| !u.is_empty())
        .ok_or(())?;
    let path = url_to_path(url, base);
    let available = r.get("available_range");
    let origin = available.and_then(read_range).map_or(Tick(0), |r| r.0);
    let media_rate = available
        .and_then(|a| a.get("duration"))
        .and_then(read_rt)
        .and_then(|(_, r)| rate_from_f64(r))
        .unwrap_or(out.rate);
    let length = available.and_then(read_range).map(|r| r.1);
    let media = match out.media.iter().position(|m| m.path == path) {
        Some(i) => i,
        None => {
            let name = r
                .get("name")
                .and_then(Value::as_str)
                .filter(|n| !n.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| path.file_name().unwrap_or_default().to_string_lossy().into_owned());
            out.media.push(Media {
                kind: kind_of(&path, !audio, audio),
                path,
                name,
                rate: media_rate,
                length: length.unwrap_or(Tick(0)),
                picture: None,
                sound: None,
            });
            out.media.len() - 1
        }
    };
    let m = &mut out.media[media];
    if audio {
        m.sound.get_or_insert((48_000, 2));
    } else {
        m.picture.get_or_insert((out.width, out.height));
    }
    let mut speed = 1.0;
    let mut other = false;
    for e in c.get("effects").and_then(Value::as_array).into_iter().flatten() {
        match schema(e) {
            "LinearTimeWarp" => {
                speed *= e.get("time_scalar").and_then(Value::as_f64).unwrap_or(1.0);
            }
            "FreezeFrame" => speed = 0.0,
            _ => other = true,
        }
    }
    let item = Item {
        media,
        name: c.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
        start,
        frames,
        source_in: Tick((src.0 - origin.0).max(0)),
        speed,
        enabled: c.get("enabled").and_then(Value::as_bool).unwrap_or(true),
        link: c["metadata"]["katarina"]["link"].as_u64().map(|l| l as u32),
        channel: c["metadata"]["katarina"]["channel"].as_u64().map(|l| l as u16),
        gain: None,
    };
    Ok((item, other))
}
