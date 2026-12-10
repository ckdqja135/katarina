//! 동기화(FilmCraft `crates/engine/src/sync.rs`와 같다): 클립 ▸ 동기화…와 멀티 카메라 소스 시퀀스 만들기가 쓰는
//! 기준점.
//!
//! 클립마다 모두에게 같은 한 순간에 해당하는 원본 시간(**기준점**)을 찾는다(같은 순간 = 원본 시간 − 기준점). 그
//! 순간이 같은 시퀀스 시간에 오게 놓는다.
//!
//! | 방법 | 기준점 |
//! |---|---|
//! | 시작 표시 | 시작 표시(프로젝트 항목은 소스의 시작 표시, 없으면 처음. 타임라인 클립은 쓰는 구간의 시작) |
//! | 끝 표시 | 끝 표시(끝은 들지 않는다) |
//! | 타임코드 | −(시작 타임코드), 시를 무시할 수 있다 |
//! | 클립 마커 | 첫 소스 마커(이름을 주면 그 이름의 첫 마커. 타임라인 클립은 쓰는 구간 안의 것) |
//! | 오디오 | 소리 파형을 맞대어 찾은 값(앱이 미디어 계층으로 찾아 명령에 담는다) |
//!
//! **오프셋**(프레임)은 기준 클립이 아닌 클립들을 그만큼 뒤로 민다(알고 있는 지연을 바로잡는다).

use crate::edit::EditError;
use crate::model::{AssetId, ClipId, MediaAsset, MediaInfo, TrackId};
use crate::speed::FULL_SPEED;
use crate::time::{FrameRate, SeqFrame, Tick};
use crate::timeline::{Clip, Ids, Sequence, TrackKind};

/// 동기화 방법(만들기 창의 "동기화 지점", 클립 ▸ 동기화…).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SyncPoint {
    #[default]
    InPoints,
    OutPoints,
    Timecode {
        ignore_hours: bool,
    },
    /// 이름이 `name`인 첫 소스 마커(대소문자는 가리지 않는다). 비우면 첫 마커.
    ClipMarkers {
        name: String,
    },
    /// 소리로 찾은 기준점(원본 시간, 음수일 수 있다): (원본 번호나 대표 클립 번호, 기준점).
    Audio(Vec<(u64, Tick)>),
}

/// 기준점을 찾을 클립 하나.
pub(crate) struct SyncSource<'a> {
    /// 오디오 기준점을 찾는 열쇠(원본 번호나 대표 클립 번호).
    pub key: u64,
    pub info: &'a MediaInfo,
    /// 항목의 시작 타임코드([`crate::MediaAsset::start_timecode`]).
    pub timecode: Option<&'a str>,
    /// 시작·끝 표시(원본 시간).
    pub marks: (Tick, Tick),
    /// 쓸 수 있는 소스 마커(원본 시간, 이름).
    pub markers: Vec<(Tick, &'a str)>,
}

/// 타임코드 `HH:MM:SS:FF`(드롭 프레임이면 마지막 구분자가 `;`나 `.`)의 (시, 분, 초, 프레임, 드롭 프레임). 시는
/// 24 미만, 프레임은 1000 미만이다(파일의 엉뚱한 태그로 시간이 넘치지 않게).
pub fn parse_timecode(text: &str) -> Option<(i64, i64, i64, i64, bool)> {
    let text = text.trim();
    let drop = text.contains([';', '.']);
    let parts: Vec<i64> = text
        .split([':', ';', '.'])
        .map(|p| p.parse::<i64>().ok().filter(|n| *n >= 0))
        .collect::<Option<_>>()?;
    let [h, m, s, f] = parts[..] else { return None };
    (h < 24 && m < 60 && s < 60 && f < 1000).then_some((h, m, s, f, drop))
}

/// 타임코드가 가리키는 시간(`rate`로 센 프레임 번호의 시간). 드롭 프레임은 29.97·59.94에서 10분마다가 아닌 매분 처음
/// 2·4개 번호를 건너뛴다.
pub fn timecode_time(text: &str, rate: FrameRate, ignore_hours: bool) -> Option<Tick> {
    let (h, m, s, f, drop) = parse_timecode(text)?;
    let h = if ignore_hours { 0 } else { h };
    let fps = rate.as_f64().round().max(1.0) as i64;
    let mut frame = ((h * 60 + m) * 60 + s) * fps + f;
    if drop && fps % 30 == 0 {
        let dropped = 2 * fps / 30;
        let minutes = h * 60 + m;
        frame -= dropped * (minutes - minutes / 10);
    }
    Some(rate.frame_to_tick(frame))
}

/// 클립 하나의 기준점.
pub(crate) fn anchor(point: &SyncPoint, source: &SyncSource<'_>) -> Result<Tick, EditError> {
    let found = match point {
        SyncPoint::InPoints => Some(source.marks.0),
        SyncPoint::OutPoints => Some(source.marks.1),
        SyncPoint::Timecode { ignore_hours } => source
            .timecode
            .and_then(|tc| timecode_time(tc, source.info.frame_rate, *ignore_hours))
            .map(|t| Tick(-t.0)),
        SyncPoint::ClipMarkers { name } => {
            let wanted = name.trim().to_lowercase();
            source
                .markers
                .iter()
                .filter(|(_, n)| wanted.is_empty() || n.trim().to_lowercase() == wanted)
                .map(|(t, _)| *t)
                .min()
        }
        SyncPoint::Audio(found) => found.iter().find(|(key, _)| *key == source.key).map(|(_, t)| *t),
    };
    found.ok_or(EditError::NoSyncPoint)
}

/// 클립 ▸ 동기화…가 함께 옮기는 묶음(연결 클립들)과 기준점을 찾을 대표 클립.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncUnit {
    pub members: Vec<ClipId>,
    pub representative: ClipId,
}

/// 대표 클립이 쓰는 원본 구간(시작, 끝)과 원본 시간 `t`가 놓이는 시퀀스 시간(틱). 앞으로 고르게 재생하는 클립만.
fn timing(clip: &Clip, rate: FrameRate) -> Option<((Tick, Tick), impl Fn(Tick) -> i128)> {
    let pace = clip.pace;
    if pace.reverse || pace.hold.is_some() || clip.remap.is_some() || pace.speed == 0 {
        return None;
    }
    let length = pace.scale(rate.frame_to_tick(clip.frames));
    let start = rate.frame_to_tick(clip.start.0);
    let source_in = clip.source_in;
    let at = move |t: Tick| {
        i128::from(start.0) + i128::from(t.0 - source_in.0) * i128::from(FULL_SPEED) / i128::from(pace.speed)
    };
    Some(((source_in, Tick(source_in.0 + length.0)), at))
}

impl Sequence {
    /// 클립 ▸ 동기화…의 묶음: 고른 클립(과 연결 클립)을 연결 묶음으로 나누고, 묶음마다 대표 클립(소리로 맞추면 오디오
    /// 클립, 아니면 영상 클립, 아래 트랙부터)을 고른다. 기준 묶음은 대표가 영상이고 가장 아래 트랙인 것이다(FilmCraft와
    /// 같다). (묶음들, 기준 묶음의 번호).
    pub fn sync_units(&self, clips: &[ClipId], audio_first: bool) -> Result<(Vec<SyncUnit>, usize), EditError> {
        let chosen = self.with_links(clips)?;
        let place = |id: ClipId| -> Option<(TrackKind, usize)> {
            let track = self.track_of(id).ok()?;
            let list = |kind| match kind {
                TrackKind::Video => &self.video,
                TrackKind::Audio => &self.audio,
            };
            [TrackKind::Video, TrackKind::Audio]
                .into_iter()
                .find_map(|kind| list(kind).iter().position(|t| t.id == track).map(|i| (kind, i)))
        };
        let mut units: Vec<(SyncUnit, (TrackKind, usize))> = Vec::new();
        let mut seen: Vec<ClipId> = Vec::new();
        for &id in &chosen {
            if seen.contains(&id) {
                continue;
            }
            let link = self.clip(id).and_then(|(_, c)| c.link);
            let members: Vec<ClipId> = match link {
                Some(link) => chosen
                    .iter()
                    .copied()
                    .filter(|o| self.clip(*o).is_some_and(|(_, c)| c.link == Some(link)))
                    .collect(),
                None => vec![id],
            };
            seen.extend(&members);
            let representative = members
                .iter()
                .filter_map(|m| place(*m).map(|p| (*m, p)))
                .min_by_key(|(_, (kind, index))| ((*kind == TrackKind::Audio) != audio_first, *index))
                .ok_or(EditError::ClipNotFound(id))?;
            units.push((
                SyncUnit {
                    members,
                    representative: representative.0,
                },
                representative.1,
            ));
        }
        if units.len() < 2 {
            return Err(EditError::NothingToSync);
        }
        let reference = (0..units.len())
            .min_by_key(|&i| (units[i].1.0 != TrackKind::Video, units[i].1.1))
            .expect("two units");
        Ok((units.into_iter().map(|(u, _)| u).collect(), reference))
    }

    /// 클립 ▸ 동기화…: 묶음마다 기준점이 기준 묶음의 기준점과 같은 시퀀스 시간에 오게 옮긴다(덮어쓰기, 프레임 단위).
    /// 기준 묶음은 `reference` 트랙에 클립이 있는 것이다(없으면 [`Self::sync_units`]가 고른 것). 다른 묶음은 거기서
    /// `offset`프레임 더 뒤에 놓는다. 시퀀스 처음보다 앞으로 가는 묶음이 있으면 모두를 그만큼 뒤로 민다. `source`는
    /// 원본의 정보와 소스 마커(시간, 이름)다.
    pub(crate) fn synchronize<'a>(
        &mut self,
        clips: &[ClipId],
        point: &SyncPoint,
        offset: i64,
        reference: Option<TrackId>,
        source: impl Fn(AssetId) -> Option<(&'a MediaAsset, Vec<(Tick, &'a str)>)>,
        ids: &mut Ids,
    ) -> Result<(), EditError> {
        let (units, lowest) = self.sync_units(clips, matches!(point, SyncPoint::Audio(_)))?;
        let reference = match reference {
            Some(track) => units
                .iter()
                .position(|u| u.members.iter().any(|m| self.track_of(*m).ok() == Some(track)))
                .ok_or(EditError::NoSyncPoint)?,
            None => lowest,
        };
        let rate = self.frame_rate();
        let mut times = Vec::new();
        for unit in &units {
            let (_, clip) = self.clip(unit.representative).expect("listed");
            let ((from, to), at) = timing(clip, rate).ok_or(EditError::NoSyncPoint)?;
            let (asset, markers) = source(clip.asset).ok_or(EditError::NoSyncPoint)?;
            let found = anchor(
                point,
                &SyncSource {
                    key: clip.id.0,
                    info: &asset.info,
                    timecode: asset.start_timecode(),
                    marks: (from, to),
                    markers: markers.into_iter().filter(|(m, _)| from <= *m && *m < to).collect(),
                },
            )?;
            times.push(at(found));
        }
        let frame = i128::from(rate.frame_to_tick(1).0);
        let mut deltas: Vec<i64> = times
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let d = times[reference] - t;
                let frames = (if d >= 0 {
                    (d + frame / 2) / frame
                } else {
                    -((-d + frame / 2) / frame)
                }) as i64;
                if i == reference { frames } else { frames + offset }
            })
            .collect();
        let earliest = units
            .iter()
            .zip(&deltas)
            .flat_map(|(u, d)| {
                u.members
                    .iter()
                    .filter_map(|m| self.clip(*m))
                    .map(move |(_, c)| c.start.0 + d)
            })
            .min()
            .unwrap_or(0);
        if earliest < 0 {
            deltas.iter_mut().for_each(|d| *d -= earliest);
        }
        if deltas.iter().all(|d| *d == 0) {
            return Err(EditError::Unchanged);
        }
        self.transaction(|seq| {
            for (unit, delta) in units.iter().zip(deltas) {
                if delta != 0 {
                    seq.move_clips(&unit.members, delta, 0, 0, false, false, ids)?;
                }
            }
            Ok(())
        })
    }
}

/// 원본들을 `point`로 맞출 때 원본마다 놓을 시퀀스 프레임(가장 이른 것이 0). 첫 원본이 기준이고, 다른 원본은
/// `offset`프레임 더 뒤에 놓는다.
pub(crate) fn placements(
    point: &SyncPoint,
    offset: i64,
    sources: &[SyncSource<'_>],
    rate: FrameRate,
) -> Result<Vec<SeqFrame>, EditError> {
    let mut anchors: Vec<Tick> = sources.iter().map(|s| anchor(point, s)).collect::<Result<_, _>>()?;
    // 기준점이 이르면 그만큼 뒤에 놓인다.
    let shift = rate.frame_to_tick(offset);
    anchors.iter_mut().skip(1).for_each(|a| a.0 -= shift.0);
    let latest = anchors.iter().copied().max().unwrap_or(Tick(0));
    Ok(anchors
        .iter()
        .map(|a| SeqFrame(rate.tick_to_frame(Tick(latest.0 - a.0))))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timecodes_count_frames_and_drop_frame_skips_numbers() {
        let fps30 = FrameRate::new(30, 1).unwrap();
        let ntsc = FrameRate::new(30_000, 1001).unwrap();
        assert_eq!(parse_timecode("01:02:03:04"), Some((1, 2, 3, 4, false)));
        assert_eq!(parse_timecode("01:02:03;04"), Some((1, 2, 3, 4, true)));
        assert_eq!(parse_timecode("1:02:03"), None);
        assert_eq!(parse_timecode("00:61:00:00"), None);
        let frames = |tc, rate: FrameRate, ignore| rate.tick_to_frame(timecode_time(tc, rate, ignore).unwrap());
        assert_eq!(frames("00:00:01:00", fps30, false), 30);
        assert_eq!(frames("01:00:00:00", fps30, false), 108_000);
        assert_eq!(frames("01:00:00:05", fps30, true), 5);
        // 드롭 프레임: 1분 뒤의 첫 번호는 ;02이고, 10분째는 건너뛰지 않는다. 한 시간은 107892프레임.
        assert_eq!(frames("00:01:00;02", ntsc, false), 1800);
        assert_eq!(frames("00:10:00;00", ntsc, false), 17_982);
        assert_eq!(frames("01:00:00;00", ntsc, false), 107_892);
    }
}
