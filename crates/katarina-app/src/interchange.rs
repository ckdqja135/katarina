//! 다른 편집 프로그램과 주고받는 파일(파일 ▸ 내보내기): Avid Log Exchange(.ale) 클립 기록과 CMX 3600 EDL.
//!
//! 형식은 FilmCraft(`crates/interchange/src/ale.rs`, `edl.rs`와 craft-libs의 작성기)와 같다. Katarina에는
//! 미디어의 시작 타임코드와 테이프 이름이 없으므로 원본 위치는 00:00:00:00부터 세고, 릴 이름은 파일 이름에서
//! 만든다.

use std::collections::HashMap;
use std::path::Path;

use katarina_core::{FrameRate, Label, MediaAsset, MediaKind, Sequence, TransitionKind};
use katarina_i18n::{t, tc};

/// `frame`을 `HH:MM:SS:FF`로 쓴다. `drop`이면 29.97·59.94의 드롭 프레임 번호(`;`)다.
pub fn timecode(frame: i64, rate: FrameRate, drop: bool) -> String {
    let nominal = (rate.as_f64().round() as i64).max(1);
    let dropped = match (drop, rate.num(), rate.den()) {
        (true, 30_000, 1001) => 2,
        (true, 60_000, 1001) => 4,
        _ => 0,
    };
    let mut f = frame.max(0);
    if dropped > 0 {
        // 10분마다를 뺀 매분 처음 번호들을 건너뛴다.
        let (per_10, per_1) = (nominal * 600 - dropped * 9, nominal * 60 - dropped);
        let (tens, rest) = (f / per_10, f % per_10);
        f += dropped * 9 * tens;
        if rest >= dropped {
            f += dropped * ((rest - dropped) / per_1);
        }
    }
    let separator = if dropped > 0 { ';' } else { ':' };
    format!(
        "{:02}:{:02}:{:02}{separator}{:02}",
        f / (nominal * 3600),
        f / (nominal * 60) % 60,
        f / nominal % 60,
        f % nominal
    )
}

/// 드롭 프레임으로 세는 프레임 레이트(29.97, 59.94).
pub fn is_drop_frame(rate: FrameRate) -> bool {
    matches!((rate.num(), rate.den()), (30_000, 1001) | (60_000, 1001))
}

/// 프레임 레이트의 글: `24`, `23.976`, `29.97`.
fn fps_text(rate: FrameRate) -> String {
    if rate.den() == 1 {
        return rate.num().to_string();
    }
    let text = format!("{:.3}", rate.as_f64());
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// 칸에 넣을 글(탭과 줄바꿈은 빈칸으로).
fn clean(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// 기록할 수 있는 원본: 영상과 소리 파일(사진, 시퀀스, 그래픽은 뺀다).
pub fn loggable(asset: &MediaAsset) -> bool {
    matches!(asset.info.kind, MediaKind::Movie | MediaKind::AudioOnly)
}

/// `assets`의 Avid Log Exchange 기록(탭으로 나눈 글, CRLF). 기록할 원본이 없으면 `None`. 프레임 레이트는 첫 영상
/// 원본의 것이다(FilmCraft와 같이 모든 줄에 쓴다. 영상이 없으면 24).
pub fn write_ale(assets: &[&MediaAsset]) -> Option<String> {
    let rows: Vec<&MediaAsset> = assets.iter().copied().filter(|a| loggable(a)).collect();
    if rows.is_empty() {
        return None;
    }
    let video = rows
        .iter()
        .find_map(|a| a.info.video.as_ref().map(|v| (a.info.frame_rate, v.height)));
    let (rate, height) = video.unwrap_or((FrameRate::new(24, 1).expect("valid"), 1080));
    let sample_rate = rows
        .iter()
        .find_map(|a| a.info.audio.as_ref().map(|s| s.sample_rate))
        .unwrap_or(48_000);
    let video_format = match height {
        1080 => "1080",
        720 => "720",
        480 | 486 => "NTSC",
        576 => "PAL",
        _ => "CUSTOM",
    };
    let audio_format = if sample_rate >= 48_000 { "48khz" } else { "44khz" };
    let mut lines = vec![
        "Heading".to_string(),
        "FIELD_DELIM\tTABS".into(),
        format!("VIDEO_FORMAT\t{video_format}"),
        format!("AUDIO_FORMAT\t{audio_format}"),
        format!("FPS\t{}", fps_text(rate)),
        String::new(),
        "Column".into(),
        "Name\tTracks\tStart\tEnd\tTape\tSource File\tDescription\tScene\tTake\tShot\tLog Note\tComment".into(),
        String::new(),
        "Data".into(),
    ];
    for asset in rows {
        let info = &asset.info;
        let mut tracks = if info.video.is_some() {
            "V".to_string()
        } else {
            String::new()
        };
        for channel in 1..=info.audio.as_ref().map_or(0, |a| a.channels) {
            tracks.push_str(&format!("A{channel}"));
        }
        let end = rate.tick_to_frame(info.duration()).max(1);
        let cells = [
            clean(&asset.name()),
            tracks,
            timecode(0, rate, false),
            timecode(end, rate, false),
            String::new(),
            clean(&info.path.display().to_string()),
        ];
        lines.push(format!("{}\t\t\t\t\t\t", cells.join("\t")));
    }
    Some(lines.iter().map(|l| format!("{l}\r\n")).collect())
}

/// EDL 한 줄 묶음: 이벤트 줄과 뒤따르는 줄(속도, 설명).
struct Event {
    rec_in: i64,
    /// V는 0, A1~A4는 1~4(같은 자리에서는 V 먼저).
    order: usize,
    lines: Vec<String>,
}

/// 트랙에 놓인 컷 하나.
#[derive(Clone)]
struct Cut {
    track: usize,
    reel: String,
    name: String,
    path: String,
    src_in: i64,
    rec_in: i64,
    rec_out: i64,
    link: Option<katarina_core::LinkId>,
    /// 속도 줄(M2), 100%가 아니면.
    speed: Option<f64>,
}

/// 원본 이름에서 릴 이름: 대문자 `A-Z0-9_-`(나머지는 `_`), 8글자, 비면 `AX`.
fn reel_of(stem: &str) -> String {
    let reel: String = stem
        .chars()
        .map(|c| c.to_ascii_uppercase())
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(8)
        .collect();
    if reel.is_empty() { "AX".into() } else { reel }
}

/// `sequence`의 CMX 3600 EDL(V1, A1~A4)과 경고들. 원본 파일 경로는 EDL 폴더 `folder` 안이면 그에 대한 상대 경로로
/// 쓴다. 이벤트는 기록 위치 순, 같은 자리에서는 V가 먼저다. 연결된 같은 컷은 한 이벤트로 합친다(V+A1 `B`,
/// A1+A2 `AA`, V+A1+A2 `AA/V`, V+A2 `A2/V`). 빈 구간은 쓰지 않는다. V1의 디졸브는 두 줄(같은 번호)로 쓴다.
pub fn write_edl(sequence: &Sequence, assets: &[MediaAsset], folder: &Path) -> (String, Vec<String>) {
    let rate = sequence.frame_rate();
    let drop = is_drop_frame(rate);
    let tc = |f: i64| timecode(f, rate, drop);
    let nominal = rate.as_f64().round();
    let mut warnings = Vec::new();
    let mut warned_remap = false;
    let audio = sequence.audio_tracks();
    if audio.len() > 4 && audio[4..].iter().any(|t| !t.clips().is_empty()) {
        warnings.push(t!("A5 이후의 오디오 트랙은 EDL에 쓰지 않았습니다.").to_string());
    }
    let tracks: Vec<(usize, &katarina_core::Track)> = sequence
        .video_tracks()
        .first()
        .into_iter()
        .chain(audio.iter().take(4))
        .enumerate()
        .collect();
    // 릴 이름: 다른 원본과 겹치면 번호를 붙인다("INTERVIE", "INTERVI2").
    let mut reels: HashMap<katarina_core::AssetId, String> = HashMap::new();
    let mut taken: Vec<String> = Vec::new();
    let mut cuts: Vec<Cut> = Vec::new();
    // V2 이상은 쓰지 않는다(FilmCraft와 같다).
    for (track, t) in &tracks {
        for clip in t.clips().iter().filter(|c| !c.disabled) {
            let asset = assets.iter().find(|a| a.id == clip.asset);
            let file = asset.filter(|a| loggable(a) || a.info.kind == MediaKind::Still);
            let reel = match file {
                None => "AX".to_string(),
                Some(a) => reels
                    .entry(a.id)
                    .or_insert_with(|| {
                        let base = reel_of(&a.info.path.file_stem().unwrap_or_default().to_string_lossy());
                        let mut reel = base.clone();
                        let mut n = 2;
                        while taken.contains(&reel) {
                            let digits = n.to_string();
                            let keep: String = base.chars().take(8 - digits.len()).collect();
                            reel = format!("{keep}{digits}");
                            n += 1;
                        }
                        taken.push(reel.clone());
                        reel
                    })
                    .clone(),
            };
            let path = file.map(|a| {
                let path = &a.info.path;
                path.strip_prefix(folder).unwrap_or(path).display().to_string()
            });
            let speed = if clip.pace.hold.is_some() {
                Some(0.0)
            } else if clip.remap.is_some() {
                // 시간 다시 매기기는 EDL에 없어, 같은 원본 구간을 보이는 고른 속도로 쓴다.
                if !warned_remap {
                    warned_remap = true;
                    warnings.push(t!("시간 다시 매기기는 EDL에 고른 속도로 썼습니다.").to_string());
                }
                let span = clip.source_span(rate).0 as f64 / rate.frame_to_tick(clip.frames).0 as f64;
                (span != 1.0).then_some(span)
            } else {
                let s = f64::from(clip.pace.speed) / 10_000.0 * if clip.pace.reverse { -1.0 } else { 1.0 };
                (s != 1.0).then_some(s)
            };
            cuts.push(Cut {
                track: *track,
                reel,
                name: asset.map_or_else(|| tc!("clip_name", "그래픽").to_string(), |a| a.name()),
                path: path.unwrap_or_default(),
                src_in: rate.tick_to_frame(clip.pace.hold.unwrap_or(clip.source_in)),
                rec_in: clip.start.0,
                rec_out: clip.end().0,
                link: clip.link,
                speed,
            });
        }
    }
    // V1의 디졸브: 나가는 클립은 전환 시작에서 끝나고, 들어오는 클립은 전환 시작부터 핸들을 쓴다.
    let mut dissolves: Vec<(Cut, Cut, i64)> = Vec::new();
    if let Some(video) = sequence.video_tracks().first() {
        for t in video.transitions() {
            let (Some(from), Some(to), Some((start, _, cut))) = (t.from, t.to, video.transition_span(t)) else {
                warnings.push(t!("검정에서·검정으로의 페이드는 EDL에 컷으로 썼습니다.").to_string());
                continue;
            };
            let (Some(from), Some(to)) = (video.clip(from), video.clip(to)) else {
                continue;
            };
            let find = |id: &katarina_core::Clip| cuts.iter().position(|c| c.track == 0 && c.rec_in == id.start.0);
            let (Some(a), Some(b)) = (find(from), find(to)) else {
                continue;
            };
            let lead = cut.0 - start.0;
            cuts[a].rec_out = start.0;
            let mut incoming = cuts[b].clone();
            incoming.src_in -= lead;
            incoming.rec_in = start.0;
            let mut outgoing = cuts[a].clone();
            outgoing.src_in += start.0 - outgoing.rec_in;
            outgoing.rec_in = start.0;
            cuts[b].rec_in = i64::MIN;
            dissolves.push((outgoing, incoming, t.frames));
            if t.kind != TransitionKind::CrossDissolve {
                warnings.push(t!("검정으로 물들이기 전환은 디졸브로 썼습니다.").to_string());
            }
        }
    }
    cuts.retain(|c| c.rec_in != i64::MIN && c.rec_out > c.rec_in);
    let channel = |tracks: &[usize]| -> &'static str {
        match tracks {
            [0] => "V",
            [1] => "A",
            [2] => "A2",
            [3] => "A3",
            [4] => "A4",
            [0, 1] => "B",
            [1, 2] => "AA",
            [0, 1, 2] => "AA/V",
            [0, 2] => "A2/V",
            _ => "V",
        }
    };
    let line = |reel: &str, chan: &str, trans: &str, dur: Option<i64>, src: (i64, i64), rec: (i64, i64)| {
        let dur = dur.map_or_else(|| "   ".to_string(), |d| format!("{d:03}"));
        format!(
            "{reel:<8} {chan:<5} {trans:<4} {dur:>3} {} {} {} {}",
            tc(src.0),
            tc(src.1),
            tc(rec.0),
            tc(rec.1)
        )
    };
    let speed_line = |c: &Cut| {
        c.speed.map(|s| {
            let fps = s * nominal;
            let sign = if fps < 0.0 { "-" } else { " " };
            format!(
                "M2   {:<8}       {sign}{:05.1}                {}",
                c.reel,
                fps.abs(),
                tc(c.src_in)
            )
        })
    };
    let mut events: Vec<Event> = Vec::new();
    let mut used = vec![false; cuts.len()];
    for i in 0..cuts.len() {
        if used[i] {
            continue;
        }
        let c = &cuts[i];
        // 연결된 같은 컷(같은 원본 위치·기록 위치)을 합친다.
        let mut group = vec![i];
        if c.link.is_some() {
            for (j, other) in cuts.iter().enumerate().skip(i + 1) {
                if !used[j]
                    && other.link == c.link
                    && (other.rec_in, other.rec_out, other.src_in, &other.reel)
                        == (c.rec_in, c.rec_out, c.src_in, &c.reel)
                    && other.speed == c.speed
                {
                    group.push(j);
                }
            }
        }
        let mut members: Vec<usize> = group.iter().map(|&k| cuts[k].track).collect();
        members.sort_unstable();
        if channel(&members) == "V" && members != [0] {
            group = vec![i];
            members = vec![c.track];
        }
        for &k in &group {
            used[k] = true;
        }
        let length = c.rec_out - c.rec_in;
        let mut lines = vec![line(
            &c.reel,
            channel(&members),
            "C",
            None,
            (c.src_in, c.src_in + length),
            (c.rec_in, c.rec_out),
        )];
        lines.extend(speed_line(c));
        lines.push(format!("* FROM CLIP NAME: {}", clean(&c.name)));
        if !c.path.is_empty() {
            lines.push(format!("* SOURCE FILE: {}", clean(&c.path)));
        }
        events.push(Event {
            rec_in: c.rec_in,
            order: members[0],
            lines,
        });
    }
    for (outgoing, incoming, frames) in dissolves {
        let length = incoming.rec_out - incoming.rec_in;
        let mut lines = vec![
            line(
                &outgoing.reel,
                "V",
                "C",
                None,
                (outgoing.src_in, outgoing.src_in),
                (outgoing.rec_in, outgoing.rec_in),
            ),
            line(
                &incoming.reel,
                "V",
                "D",
                Some(frames),
                (incoming.src_in, incoming.src_in + length),
                (incoming.rec_in, incoming.rec_out),
            ),
        ];
        lines.extend(speed_line(&incoming));
        lines.push("* EFFECT NAME: CROSS DISSOLVE".into());
        lines.push(format!("* FROM CLIP NAME: {}", clean(&outgoing.name)));
        lines.push(format!("* TO CLIP NAME: {}", clean(&incoming.name)));
        if !incoming.path.is_empty() {
            lines.push(format!("* SOURCE FILE: {}", clean(&incoming.path)));
        }
        events.push(Event {
            rec_in: incoming.rec_in,
            order: 0,
            lines,
        });
    }
    events.sort_by_key(|e| (e.rec_in, e.order));
    let mut text = format!(
        "TITLE: {}\nFCM: {}\n",
        clean(&sequence.name),
        if drop { "DROP FRAME" } else { "NON-DROP FRAME" }
    );
    let mut markers: Vec<&katarina_core::Marker> = sequence.markers().iter().collect();
    markers.sort_by_key(|m| m.at);
    for (n, event) in events.iter().enumerate() {
        let number = format!("{:03}", n + 1);
        text.push('\n');
        for l in &event.lines {
            if l.starts_with('*') || l.starts_with("M2") {
                text.push_str(l);
            } else {
                text.push_str(&format!("{number}  {l}"));
            }
            text.push('\n');
        }
        // 마커는 그 자리 앞의 마지막 이벤트 뒤에.
        let end = events.get(n + 1).map_or(i64::MAX, |next| next.rec_in);
        for m in markers.iter().filter(|m| m.at.0 >= event.rec_in && m.at.0 < end) {
            text.push_str(&format!(
                "* LOC: {} {:<7} {}\n",
                tc(m.at.0),
                color_word(m.color),
                clean(&m.name)
            ));
        }
    }
    (text, warnings)
}

/// EDL 위치 표시의 색 이름(FilmCraft `edl.rs`와 같다). 사용자 지정 색 마커도 기본 색으로 쓴다.
fn color_word(label: Label) -> &'static str {
    match label {
        Label::Rose => "RED",
        Label::Green | Label::Forest => "GREEN",
        Label::Blue | Label::Iris | Label::Cerulean => "BLUE",
        Label::Teal | Label::Caribbean => "CYAN",
        Label::Magenta | Label::Purple | Label::Violet => "MAGENTA",
        Label::Lavender => "WHITE",
        Label::Brown => "BLACK",
        Label::Yellow | Label::Mango | Label::Tan => "YELLOW",
    }
}

/// 마커 보고서의 최대 마커 수와 크기(FilmCraft와 같다).
const CSV_MARKERS_MAX: usize = 100_000;
const CSV_BYTES_MAX: usize = 16 * 1024 * 1024;

/// 마커 ▸ 마커를 CSV로 내보내기…: 시퀀스의 모든 시퀀스 마커(숨긴 색, 시작·끝 표시 밖도)를 시작, 번호 순으로 쓴
/// 보고서(FilmCraft `marker_export.rs`와 같은 칸). UTF-8(BOM 없음), 모든 칸을 큰따옴표로 감싸고(안의 `"`는
/// 두 번), 줄은 CRLF로 끝난다. 타임코드는 드롭 프레임이면 `;`로 쓰고, 끝은 마커 다음 프레임이다(점 마커는 시작과
/// 같다). 사용자가 쓴 글 칸이 `=`, `+`, `-`, `@`로 시작하면 수식이 되지 않게 앞에 `'`를 붙인다. 너무 크면 그 까닭.
pub fn write_marker_csv(sequence: &Sequence) -> Result<String, String> {
    if sequence.markers().len() > CSV_MARKERS_MAX {
        return Err(t!("마커가 너무 많습니다(최대 100000개).").into());
    }
    let rate = sequence.frame_rate();
    let drop = is_drop_frame(rate);
    let tc = |frame: i64| {
        let text = timecode(frame, rate, drop);
        if drop { text.replace(':', ";") } else { text }
    };
    let mut markers: Vec<&katarina_core::Marker> = sequence.markers().iter().collect();
    markers.sort_by_key(|m| (m.at, m.id));
    let mut csv = String::from(
        "Sequence,Marker ID,Name,Comment,Kind,Color,Start Timecode,End Timecode,Duration Frames,Start Ticks,Duration Ticks,Frame Rate,Author,URL\r\n",
    );
    for m in markers {
        let fields = [
            sequence.name.clone(),
            m.id.0.to_string(),
            m.name.clone(),
            m.comment.clone(),
            m.kind.name().to_string(),
            m.color_name(),
            tc(m.at.0),
            tc(m.at.0 + m.len),
            m.len.to_string(),
            rate.frame_to_tick(m.at.0).0.to_string(),
            rate.frame_to_tick(m.len).0.to_string(),
            format!("{}/{}", rate.num(), rate.den()),
            m.author.clone(),
            m.url.clone(),
        ];
        for (i, field) in fields.iter().enumerate() {
            if i > 0 {
                csv.push(',');
            }
            csv.push('"');
            // 따옴표만으로는 표 계산 프로그램의 수식을 막지 못한다. 사용자가 쓴 글 칸만 막는다.
            if matches!(i, 0 | 2 | 3 | 5 | 12 | 13) && field.trim_start().starts_with(['=', '+', '-', '@']) {
                csv.push('\'');
            }
            for ch in field.chars() {
                if ch == '"' {
                    csv.push('"');
                }
                csv.push(ch);
            }
            csv.push('"');
        }
        csv.push_str("\r\n");
        if csv.len() > CSV_BYTES_MAX {
            return Err(t!("마커 보고서가 16MiB를 넘습니다.").into());
        }
    }
    Ok(csv)
}

#[cfg(test)]
mod tests {
    use super::*;
    use katarina_core::{AssetId, AudioStreamInfo, MediaInfo, VideoStreamInfo};

    pub(crate) fn asset(id: u64, path: &str, rate: FrameRate, frames: i64, video: bool, channels: u16) -> MediaAsset {
        MediaAsset {
            id: AssetId(id),
            info: MediaInfo {
                path: path.into(),
                kind: if video { MediaKind::Movie } else { MediaKind::AudioOnly },
                frame_rate: rate,
                frame_count: frames,
                video: video.then(|| VideoStreamInfo {
                    index: 0,
                    codec: "h264".into(),
                    width: 1920,
                    height: 1080,
                    pix_fmt: "yuv420p".into(),
                    color_space: None,
                    hdr: None,
                    interlaced: false,
                    pixel_aspect: None,
                }),
                audio: (channels > 0).then(|| AudioStreamInfo {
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
            },
            name: None,
            channel_map: None,
            timecode: None,
            tape_name: None,
            color_space: None,
            subclip: None,
            offline: false,
            proxy: None,
        }
    }

    #[test]
    fn timecodes_count_frames_with_and_without_drop_frame() {
        let ntsc = FrameRate::new(30_000, 1001).unwrap();
        assert_eq!(timecode(1800, ntsc, false), "00:01:00:00");
        assert_eq!(timecode(1800, ntsc, true), "00:01:00;02");
        assert_eq!(timecode(17982, ntsc, true), "00:10:00;00");
        assert_eq!(timecode(90, FrameRate::new(25, 1).unwrap(), true), "00:00:03:15");
        assert_eq!(fps_text(FrameRate::new(24_000, 1001).unwrap()), "23.976");
        assert_eq!(fps_text(ntsc), "29.97");
        assert_eq!(fps_text(FrameRate::new(25, 1).unwrap()), "25");
    }

    #[test]
    fn ale_lists_media_clips_with_tracks_and_times() {
        let fps24 = FrameRate::new(24, 1).unwrap();
        let movie = asset(1, "/영상/인터뷰 1.mov", fps24, 240, true, 2);
        let sound = asset(
            2,
            "/소리/음악.wav",
            FrameRate::new(48_000, 1).unwrap(),
            96_000,
            false,
            2,
        );
        let ale = write_ale(&[&movie, &sound]).unwrap();
        let lines: Vec<&str> = ale.split("\r\n").collect();
        assert_eq!(
            lines[..10],
            [
                "Heading",
                "FIELD_DELIM\tTABS",
                "VIDEO_FORMAT\t1080",
                "AUDIO_FORMAT\t48khz",
                "FPS\t24",
                "",
                "Column",
                "Name\tTracks\tStart\tEnd\tTape\tSource File\tDescription\tScene\tTake\tShot\tLog Note\tComment",
                "",
                "Data"
            ]
        );
        assert_eq!(
            lines[10],
            "인터뷰 1.mov\tVA1A2\t00:00:00:00\t00:00:10:00\t\t/영상/인터뷰 1.mov\t\t\t\t\t\t"
        );
        // 소리 파일도 첫 영상의 프레임 레이트로 센다(2초).
        assert!(
            lines[11].starts_with("음악.wav\tA1A2\t00:00:00:00\t00:00:02:00\t"),
            "{}",
            lines[11]
        );
        assert_eq!(lines.len(), 13, "ends with CRLF");
        assert!(write_ale(&[]).is_none());
    }

    /// 25fps 4초(100프레임) 영상 하나로 만든 프로젝트.
    fn project() -> katarina_core::Project {
        let mut project = katarina_core::Project::new();
        let fps25 = FrameRate::new(25, 1).unwrap();
        project.load_media(asset(1, "/media/Beach Day.mov", fps25, 100, true, 2).info);
        project
    }

    #[test]
    fn edl_merges_linked_cuts_and_lists_markers() {
        use katarina_core::{EditCommand, SeqFrame};
        let mut project = project();
        project.apply(EditCommand::AddEdit { at: SeqFrame(50) }).unwrap();
        project.apply(EditCommand::AddMarker { at: SeqFrame(60) }).unwrap();
        let (edl, warnings) = write_edl(project.sequence().unwrap(), project.assets(), Path::new("/edl"));
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            edl,
            "TITLE: 시퀀스 01\nFCM: NON-DROP FRAME\n\
             \n001  BEACH_DA B     C        00:00:00:00 00:00:02:00 00:00:00:00 00:00:02:00\n\
             * FROM CLIP NAME: Beach Day.mov\n* SOURCE FILE: /media/Beach Day.mov\n\
             \n002  BEACH_DA B     C        00:00:02:00 00:00:04:00 00:00:02:00 00:00:04:00\n\
             * FROM CLIP NAME: Beach Day.mov\n* SOURCE FILE: /media/Beach Day.mov\n\
             * LOC: 00:00:02:10 GREEN   \n"
        );
        // 같은 폴더 안의 원본은 상대 경로로 쓴다.
        let (edl, _) = write_edl(project.sequence().unwrap(), project.assets(), Path::new("/media"));
        assert!(edl.contains("* SOURCE FILE: Beach Day.mov\n"), "{edl}");
    }

    #[test]
    fn edl_writes_dissolves_and_speed() {
        use katarina_core::{EditCommand, SeqFrame, TransitionKind};
        let mut project = project();
        project.apply(EditCommand::AddEdit { at: SeqFrame(50) }).unwrap();
        let clips: Vec<_> = project.sequence().unwrap().video_tracks()[0].clips().to_vec();
        // 컷에 10프레임 디졸브(앞 5, 뒤 5).
        project
            .apply(EditCommand::ApplyTransition {
                kind: TransitionKind::CrossDissolve,
                at: SeqFrame(50),
                clips: vec![clips[0].id],
            })
            .unwrap();
        let (edl, _) = write_edl(project.sequence().unwrap(), project.assets(), Path::new("/edl"));
        assert!(edl.contains("* EFFECT NAME: CROSS DISSOLVE"), "{edl}");
        let dissolve: Vec<&str> = edl.lines().filter(|l| l.contains(" D    ")).collect();
        assert_eq!(dissolve.len(), 1, "{edl}");
        // 반 배속은 M2 줄(12.5fps).
        let second = project.sequence().unwrap().video_tracks()[0].clips()[1].id;
        project
            .apply(EditCommand::SetSpeed {
                clips: vec![second],
                speed: 5000,
                reverse: false,
                maintain_pitch: false,
                ripple: false,
                duration: None,
            })
            .unwrap();
        let (edl, _) = write_edl(project.sequence().unwrap(), project.assets(), Path::new("/edl"));
        assert!(edl.contains("M2   BEACH_DA        012.5"), "{edl}");
    }

    /// 이름이 `name`이고 레이트가 `rate`인 빈 시퀀스 하나와, 그 시퀀스에 마커를 더하고 고치는 함수.
    fn review(name: &str, rate: FrameRate) -> katarina_core::Project {
        let mut project = katarina_core::Project::new();
        project
            .apply(katarina_core::EditCommand::NewSequence {
                name: name.into(),
                width: 1920,
                height: 1080,
                frame_rate: rate,
                sample_rate: 48_000,
            })
            .unwrap();
        project
    }

    fn mark(project: &mut katarina_core::Project, at: i64, change: katarina_core::MarkerChange) {
        use katarina_core::{EditCommand, MarkerOwner, SeqFrame};
        project.apply(EditCommand::AddMarker { at: SeqFrame(at) }).unwrap();
        let seq = project.sequence().unwrap();
        let id = seq.markers().iter().map(|m| m.id).max().unwrap();
        let owner = MarkerOwner::Sequence(seq.id());
        project
            .apply(EditCommand::EditMarkers {
                owner,
                ids: vec![id],
                change: Box::new(change),
            })
            .unwrap();
    }

    fn chapter(name: &str, len: i64) -> katarina_core::MarkerChange {
        katarina_core::MarkerChange {
            name: Some(name.into()),
            comment: Some("First line\r\nSecond, \"quoted\"".into()),
            kind: Some(katarina_core::MarkerKind::Chapter),
            color: Some(katarina_core::MarkerColor::Preset(Label::Iris)),
            len: Some(len),
            ..Default::default()
        }
    }

    #[test]
    fn marker_csv_writes_sorted_unicode_review_notes_with_filmcrafts_columns() {
        let fps24 = FrameRate::new(24, 1).unwrap();
        let mut project = review("Review, 日本語", fps24);
        mark(&mut project, 48, chapter("Later", 24));
        mark(&mut project, 24, chapter("早い", 0));
        let before = project.to_json();
        let csv = write_marker_csv(project.sequence().unwrap()).unwrap();
        assert!(csv.starts_with(
            "Sequence,Marker ID,Name,Comment,Kind,Color,Start Timecode,End Timecode,Duration Frames,Start Ticks,Duration Ticks,Frame Rate,Author,URL\r\n"
        ));
        assert!(csv.contains("\"Review, 日本語\","), "{csv}");
        assert!(
            csv.contains("\"早い\",\"First line\r\nSecond, \"\"quoted\"\"\",\"Chapter\",\"Iris\""),
            "{csv}"
        );
        assert!(
            csv.find("早い").unwrap() < csv.find("Later").unwrap(),
            "sorted by start"
        );
        assert!(
            csv.contains(
                "\"00:00:02:00\",\"00:00:03:00\",\"24\",\"508032000000\",\"254016000000\",\"24/1\",\"\",\"\"\r\n"
            ),
            "{csv}"
        );
        // 점 마커의 끝은 시작과 같다.
        assert!(csv.contains("\"00:00:01:00\",\"00:00:01:00\",\"0\""), "{csv}");
        assert_eq!(
            csv.matches("\r\n").count(),
            1 + 2 + 2,
            "header, two records, two notes with a line break"
        );
        // 쓰기만 하고 프로젝트는 그대로다.
        assert_eq!(project.to_json(), before);
    }

    #[test]
    fn marker_csv_keeps_custom_colours_authors_and_drop_frame() {
        use katarina_core::{HexColor, MarkerChange, MarkerColor};
        let ntsc = FrameRate::new(30_000, 1001).unwrap();
        let mut project = review("DF", ntsc);
        mark(
            &mut project,
            1800,
            MarkerChange {
                name: Some("Note".into()),
                author: Some("Editor 日本語".into()),
                url: Some("https://example.com/review?q=1,2&take=\"B\"".into()),
                color: Some(MarkerColor::Custom(HexColor::parse("#ffffff").unwrap())),
                len: Some(30),
                ..Default::default()
            },
        );
        let csv = write_marker_csv(project.sequence().unwrap()).unwrap();
        assert!(csv.contains("\"Comment\",\"#FFFFFF\""), "{csv}");
        assert!(csv.contains("\"00;01;00;02\",\"00;01;01;02\",\"30\""), "{csv}");
        assert!(csv.contains("\"30000/1001\""), "{csv}");
        assert!(
            csv.ends_with("\"Editor 日本語\",\"https://example.com/review?q=1,2&take=\"\"B\"\"\"\r\n"),
            "{csv}"
        );
    }

    #[test]
    fn marker_csv_escapes_spreadsheet_formulas_in_user_text_and_writes_only_a_header_when_empty() {
        use katarina_core::MarkerChange;
        let fps24 = FrameRate::new(24, 1).unwrap();
        for text in ["=1+1", "+1+1", "-1+1", "@SUM(1)", "\t =1+1"] {
            let mut project = review(text, fps24);
            mark(
                &mut project,
                0,
                MarkerChange {
                    name: Some(text.into()),
                    comment: Some(text.into()),
                    author: Some(text.replace('\t', " ")),
                    ..Default::default()
                },
            );
            let csv = write_marker_csv(project.sequence().unwrap()).unwrap();
            // 시퀀스 이름은 앞뒤 공백 없이 저장된다.
            let quoted = |t: &str| format!("\"'{t}\"");
            assert!(csv.contains(&quoted(text.trim())), "{csv}");
            assert!(csv.matches(&quoted(text)).count() >= 2, "name and notes: {csv}");
            assert!(csv.contains(&quoted(&text.replace('\t', " "))), "{csv}");
            assert!(!csv.contains("\"'00:"), "timecodes stay as they are");
        }
        let empty = review("Empty", fps24);
        let csv = write_marker_csv(empty.sequence().unwrap()).unwrap();
        assert_eq!(csv.lines().count(), 1);
    }

    #[test]
    fn edl_locators_use_the_marker_colour_word() {
        use katarina_core::{EditCommand, MarkerChange, MarkerColor, SeqFrame};
        let mut project = project();
        project.apply(EditCommand::AddMarker { at: SeqFrame(10) }).unwrap();
        mark(
            &mut project,
            20,
            MarkerChange {
                name: Some("Fix".into()),
                color: Some(MarkerColor::Preset(Label::Rose)),
                ..Default::default()
            },
        );
        mark(
            &mut project,
            30,
            MarkerChange {
                color: Some(MarkerColor::Preset(Label::Mango)),
                ..Default::default()
            },
        );
        let (edl, _) = write_edl(project.sequence().unwrap(), project.assets(), Path::new("/edl"));
        assert!(edl.contains("* LOC: 00:00:00:10 GREEN   \n"), "{edl}");
        assert!(edl.contains("* LOC: 00:00:00:20 RED     Fix\n"), "{edl}");
        assert!(edl.contains("* LOC: 00:00:01:05 YELLOW  \n"), "{edl}");
        for (label, word) in [
            (Label::Forest, "GREEN"),
            (Label::Cerulean, "BLUE"),
            (Label::Caribbean, "CYAN"),
            (Label::Violet, "MAGENTA"),
            (Label::Lavender, "WHITE"),
            (Label::Brown, "BLACK"),
            (Label::Tan, "YELLOW"),
        ] {
            assert_eq!(color_word(label), word);
        }
    }
}
