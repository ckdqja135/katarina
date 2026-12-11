//! 클립의 재생 속도: 속도/지속 시간(속도, 역방향, 오디오 피치 유지, 리플)과 프레임 고정(FilmCraft
//! `crates/engine/src/commands.rs`의 `clip.speedDuration`, `crates/edit/src/lib.rs`의 `set_speed_group`,
//! `crates/engine/src/clip_ops/video_options.rs`의 프레임 고정, 프리미어와 같다).
//!
//! 클립은 원본의 `[source_in, source_in + 원본 길이)`를 쓴다. 원본 길이는 클립 길이에 속도를 곱한
//! 것이고(프레임 고정이면 한 프레임), 역방향이면 그 구간을 끝에서 처음으로 보인다. 그래서 클립의 시작을
//! 옮기면 정방향은 `source_in`이, 역방향은 원본 구간의 끝이 움직이고, 클립의 끝을 옮기면 그 반대다.

use serde::{Deserialize, Serialize};

use crate::edit::{Edge, EditError, SourceLength};
use crate::model::{AssetId, ClipId};
use crate::time::{FrameRate, SeqFrame, Tick};
use crate::timeline::{Clip, Ids, LinkMap, Sequence, TrackKind};

/// 속도의 범위(0.01% 단위): 0.01%–10000%(FilmCraft·프리미어와 같다).
pub const SPEED_RANGE: (u32, u32) = (1, 1_000_000);
/// 100%.
pub const FULL_SPEED: u32 = 10_000;
/// 프레임 고정 세그먼트의 길이(초, FilmCraft와 같다).
pub const HOLD_SEGMENT_SECONDS: i64 = 2;

/// 클립이 원본을 읽는 빠르기.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Pace {
    /// 속도(0.01% 단위, 10000이 100%).
    pub speed: u32,
    /// 역방향: 원본 구간을 끝에서 처음으로.
    pub reverse: bool,
    /// 오디오 피치 유지: 빠르게·느리게 해도 소리의 높이를 그대로 둔다(아니면 높아지거나 낮아진다).
    pub maintain_pitch: bool,
    /// 프레임 고정: 이 원본 시각의 한 장을 클립 내내 보인다.
    pub hold: Option<Tick>,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            speed: FULL_SPEED,
            reverse: false,
            maintain_pitch: false,
            hold: None,
        }
    }
}

impl Pace {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// 원본을 1:1로 읽는지(속도 100%, 정방향, 프레임 고정 아님).
    pub fn is_normal(&self) -> bool {
        self.speed == FULL_SPEED && !self.reverse && self.hold.is_none()
    }

    /// 속도를 곱한 원본 시간.
    pub fn scale(&self, t: Tick) -> Tick {
        Tick((i128::from(t.0) * i128::from(self.speed) / i128::from(FULL_SPEED)) as i64)
    }
}

impl Clip {
    /// 원본에서 쓰는 길이: 클립 길이 × 속도(프레임 고정이면 한 프레임, 시간 다시 매기기면 그 끝까지).
    pub fn source_span(&self, rate: FrameRate) -> Tick {
        if self.pace.hold.is_some() {
            return rate.frame_to_tick(1);
        }
        if let Some(remap) = &self.remap {
            // 정지 구간이나 거꾸로 재생 안에서 끝나는 클립도 한 프레임은 쓴다.
            let span = remap.source_at(self.source_in, self.frames as f64, rate).0 - self.source_in.0;
            return Tick(span.max(rate.frame_to_tick(1).0));
        }
        self.pace.scale(rate.frame_to_tick(self.frames))
    }

    /// 원본 시각 `source`의 프레임(`source_rate` 격자)이 처음 보이는 시퀀스 위치(역방향 프레임 일치). 클립이 그
    /// 프레임을 보이지 않으면 `None`.
    pub fn frame_showing(&self, source: Tick, source_rate: FrameRate, rate: FrameRate) -> Option<SeqFrame> {
        let want = source_rate.tick_to_frame(source);
        (self.start.0..self.end().0)
            .map(SeqFrame)
            .find(|at| source_rate.tick_to_frame(self.source_at(*at, rate)) == want)
    }

    /// 시퀀스 위치 `at`에 보이는 원본 시각. 클립 밖의 위치도 같은 식으로 잇는다(전환의 여분).
    /// `rate`는 시퀀스 프레임 레이트.
    pub fn source_at(&self, at: SeqFrame, rate: FrameRate) -> Tick {
        if let Some(hold) = self.pace.hold {
            return hold;
        }
        let f = at.0 - self.start.0;
        if let Some(remap) = &self.remap {
            return remap.source_at(self.source_in, f as f64, rate);
        }
        if self.pace.reverse {
            let end = self.source_in.0 + self.source_span(rate).0;
            Tick(end - self.pace.scale(rate.frame_to_tick(f + 1)).0)
        } else {
            Tick(self.source_in.0 + self.pace.scale(rate.frame_to_tick(f)).0)
        }
    }

    /// 원본에서 쓰는 구간의 끝 시각.
    pub fn source_out(&self, rate: FrameRate) -> Tick {
        Tick(self.source_in.0 + self.source_span(rate).0)
    }

    /// 클립의 시작을 `delta`프레임 옮길 때(길이는 그만큼 줄어든다)의 `source_in`.
    pub fn source_in_after_start_move(&self, delta: i64, rate: FrameRate) -> Tick {
        if let Some(remap) = &self.remap {
            remap.head_moved(self.source_in, delta, rate).0
        } else if self.pace.hold.is_some() || self.pace.reverse {
            self.source_in
        } else {
            Tick(self.source_in.0 + self.pace.scale(rate.frame_to_tick(delta)).0)
        }
    }

    /// 클립의 시작을 `delta`프레임 옮길 때의 시간 다시 매기기([`Remap::head_moved`]): 머리가 정지 구간이나 거꾸로
    /// 재생 안에 놓이면 남은 만큼만 남는다. [`Clip::source_in_after_start_move`]와 함께 쓴다.
    pub fn remap_after_start_move(&self, delta: i64, rate: FrameRate) -> Option<crate::remap::Remap> {
        let remap = self.remap.as_ref()?;
        Some(remap.head_moved(self.source_in, delta, rate).1)
    }

    /// 클립의 끝을 `delta`프레임 옮길 때(길이는 그만큼 늘어난다)의 `source_in`.
    pub fn source_in_after_end_move(&self, delta: i64, rate: FrameRate) -> Tick {
        if self.pace.reverse && self.pace.hold.is_none() {
            Tick(self.source_in.0 - self.pace.scale(rate.frame_to_tick(delta)).0)
        } else {
            self.source_in
        }
    }

    /// 클립을 `at`에서 나눌 때 (왼쪽, 오른쪽) 조각의 `source_in`.
    pub fn split_sources(&self, at: SeqFrame, rate: FrameRate) -> (Tick, Tick) {
        let f = at.0 - self.start.0;
        if self.pace.hold.is_some() {
            (self.source_in, self.source_in)
        } else if self.pace.reverse {
            let left = self.source_in_after_end_move(f - self.frames, rate);
            (left, self.source_in)
        } else {
            (self.source_in, self.source_in_after_start_move(f, rate))
        }
    }

    /// 밀어넣기: 쓰는 원본 구간을 `delta`프레임(속도를 곱한 만큼) 옮긴다.
    pub fn slipped(&self, delta: i64, rate: FrameRate) -> Clip {
        let shift = self.pace.scale(rate.frame_to_tick(delta));
        let shift = if self.pace.hold.is_some() {
            rate.frame_to_tick(delta)
        } else {
            shift
        };
        Clip {
            source_in: Tick(self.source_in.0 + shift.0),
            pace: Pace {
                hold: self.pace.hold.map(|h| Tick(h.0 + shift.0)),
                ..self.pace
            },
            ..self.clone()
        }
    }

    /// 원본을 1:1이 아니게 읽는 클립의 시간 표시(예: `[200%]`, 역방향이면 `[-200%]`).
    pub fn speed_label(&self) -> Option<String> {
        if self.pace.speed == FULL_SPEED && !self.pace.reverse {
            return None;
        }
        let percent = (f64::from(self.pace.speed) / 100.0).round() as i64;
        Some(format!("[{}{percent}%]", if self.pace.reverse { "-" } else { "" }))
    }

    /// 원본 쪽 시각(초): 클립 시작에서 `offset`프레임(소수 가능) 뒤에 보이는 것. 타임라인의 파형에 쓴다.
    pub fn source_seconds_at(&self, offset: f64, rate: FrameRate) -> f64 {
        let seconds = |t: Tick| t.0 as f64 / crate::time::TICKS_PER_SECOND as f64;
        if let Some(hold) = self.pace.hold {
            return seconds(hold);
        }
        if let Some(remap) = &self.remap {
            return seconds(remap.source_at(self.source_in, offset, rate));
        }
        if let Some(remix) = self.active_remix() {
            return remix.source_seconds(seconds(self.source_in) - seconds(remix.anchor) + offset / rate.as_f64());
        }
        let v = f64::from(self.pace.speed) / f64::from(FULL_SPEED);
        let moved = offset / rate.as_f64() * v;
        if self.pace.reverse {
            seconds(self.source_out(rate)) - moved
        } else {
            seconds(self.source_in) + moved
        }
    }
}

impl Sequence {
    /// 속도/지속 시간: 클립들(연결 클립도 함께)의 속도와 방향을 바꾼다. 클립은 같은 원본 구간을 새 속도로
    /// 보이도록 길이가 바뀐다(`duration`이 있으면 그 길이로 맞추고 속도를 거기서 구한다). `ripple`이 아니면
    /// 다음 클립 앞까지만 늘어나고, `ripple`이면 뒤 클립들을(동기화 잠금된 트랙도) 길이 변화만큼 민다.
    /// 프레임 고정 클립은 그대로 둔다.
    #[allow(clippy::too_many_arguments)]
    pub fn set_speed(
        &mut self,
        clips: &[ClipId],
        speed: u32,
        reverse: bool,
        maintain_pitch: bool,
        ripple: bool,
        duration: Option<i64>,
        sources: SourceLength<'_>,
    ) -> Result<(), EditError> {
        if !(SPEED_RANGE.0..=SPEED_RANGE.1).contains(&speed) || duration.is_some_and(|d| d < 1) {
            return Err(EditError::BadSpeed);
        }
        let group = self.with_links(clips)?;
        if group
            .iter()
            .any(|id| self.clip(*id).is_some_and(|(_, c)| c.remap.is_some()))
        {
            return Err(EditError::Remapped);
        }
        let rate = self.frame_rate();
        self.transaction(|seq| {
            let mut own = Vec::new();
            let mut pivot: Option<SeqFrame> = None;
            let mut shift: Option<i64> = None;
            let mut changed = false;
            for id in &group {
                let track = seq.track_of(*id)?;
                seq.unlocked(track)?;
                let old = seq.clip_copy(*id)?;
                if old.pace.hold.is_some() {
                    continue;
                }
                own.push(track);
                let span = old.source_span(rate);
                let span_frames = span.0 as f64 / rate.frame_to_tick(1).0 as f64;
                let speed = match duration {
                    // 길이를 맞추면 속도는 원본 길이 ÷ 새 길이다.
                    Some(d) => ((span_frames / d as f64 * f64::from(FULL_SPEED)).round() as u32)
                        .clamp(SPEED_RANGE.0, SPEED_RANGE.1),
                    None => speed,
                };
                let pace = Pace {
                    speed,
                    reverse,
                    maintain_pitch,
                    hold: None,
                };
                let mut frames =
                    duration.unwrap_or_else(|| (span_frames * f64::from(FULL_SPEED) / f64::from(speed)).round() as i64);
                frames = frames.max(1);
                if !ripple {
                    // 다음 클립 앞까지만 늘어난다.
                    let t = seq.track(track).expect("found");
                    let next = t
                        .clips()
                        .iter()
                        .filter(|c| c.start >= old.end() && c.id != *id)
                        .map(|c| c.start.0)
                        .min();
                    if let Some(next) = next {
                        frames = frames.min(next - old.start.0);
                    }
                }
                let mut new = Clip {
                    pace,
                    frames,
                    ..old.clone()
                };
                // 반올림으로 원본 끝을 넘으면 한 프레임씩 줄인다.
                let (_, length) = sources(old.asset).ok_or(EditError::UnknownAsset(old.asset))?;
                while new.frames > 1 && new.source_out(rate) > length {
                    new.frames -= 1;
                }
                if new.source_out(rate) > length {
                    return Err(EditError::OutOfSource(*id));
                }
                if new != old {
                    changed = true;
                }
                pivot.get_or_insert(old.end());
                let grew = new.frames - old.frames;
                shift = Some(shift.map_or(grew, |s| s.max(grew)));
                *seq.track_mut(track).expect("found").clip_mut(*id).expect("found") = new;
            }
            if !changed {
                return Err(EditError::Unchanged);
            }
            let shift = shift.unwrap_or(0);
            if ripple && shift != 0 {
                let at = pivot.expect("a clip changed");
                for track in seq.ripple_tracks(&own) {
                    let t = seq.track(track).expect("listed");
                    if shift < 0 && !t.is_free(SeqFrame(at.0 + shift), at, &group) {
                        return Err(EditError::Blocked(track));
                    }
                    let t = seq.track_mut(track).expect("listed");
                    for c in t.clips.iter_mut().filter(|c| c.start >= at && !group.contains(&c.id)) {
                        c.start.0 += shift;
                    }
                }
                if shift > 0 {
                    seq.captions_insert(at, shift);
                } else {
                    seq.captions_remove(SeqFrame(at.0 + shift), at);
                }
            }
            Ok(())
        })
    }
}

impl Sequence {
    /// 속도 조정 도구(FilmCraft `crates/edit/src/lib.rs`의 `rate_stretch_items`, 프리미어와 같다): 클립의 `edge`를
    /// `delta`프레임 끌어 길이를 바꾸고, 같은 원본 구간을 새 길이에 보이도록 속도를 맞춘다(시작을 끌면 클립 시작이
    /// 움직인다). 이웃 클립을 덮거나 한 프레임보다 짧아지지 않게, 연결 클립(`linked`)까지 가운데 가장 좁은 클립에 맞춰
    /// 함께 움직인다. 잠긴 트랙의 클립과 프레임 고정 클립은 그대로 둔다.
    pub fn rate_stretch(
        &mut self,
        clip: ClipId,
        edge: Edge,
        delta: i64,
        linked: bool,
        sources: SourceLength<'_>,
    ) -> Result<(), EditError> {
        let group = if linked {
            self.with_links(&[clip])?
        } else {
            self.clip(clip).ok_or(EditError::ClipNotFound(clip))?;
            vec![clip]
        };
        if group
            .iter()
            .any(|id| self.clip(*id).is_some_and(|(_, c)| c.remap.is_some()))
        {
            return Err(EditError::Remapped);
        }
        let mut open = Vec::new();
        let mut locked = None;
        for id in &group {
            let track = self.track_of(*id)?;
            if let Err(e) = self.unlocked(track) {
                locked = Some(e);
                continue;
            }
            if self.clip(*id).is_some_and(|(_, c)| c.pace.hold.is_none()) {
                open.push(*id);
            }
        }
        if open.is_empty() {
            return Err(locked.unwrap_or(EditError::Unchanged));
        }
        // 가장 좁은 클립에 맞춘다: 반대쪽으로만 움직일 수 있는 클립이 있으면 움직이지 않는다.
        let mut d = delta;
        for id in &open {
            let (track, c) = self.clip(*id).expect("found");
            let others = || track.clips().iter().filter(|o| o.id != *id);
            let x = match edge {
                Edge::Out => {
                    let next = others().filter(|o| o.start >= c.end()).map(|o| o.start.0).min();
                    d.clamp(-(c.frames - 1), next.map_or(i64::MAX, |n| n - c.end().0))
                }
                Edge::In => {
                    let prev = others().filter(|o| o.end() <= c.start).map(|o| o.end().0).max();
                    d.clamp(-(c.start.0 - prev.unwrap_or(0)), c.frames - 1)
                }
            };
            if x.signum() != d.signum() {
                d = 0;
            } else if x.abs() < d.abs() {
                d = x;
            }
        }
        if d == 0 {
            return Err(EditError::Unchanged);
        }
        let rate = self.frame_rate();
        self.transaction(|seq| {
            for id in &open {
                let track = seq.track_of(*id)?;
                let old = seq.clip_copy(*id)?;
                let frames = match edge {
                    Edge::Out => old.frames + d,
                    Edge::In => old.frames - d,
                };
                let span = old.source_span(rate);
                let speed = (span.0 as f64 / rate.frame_to_tick(frames).0 as f64 * f64::from(FULL_SPEED)).round();
                let mut new = Clip {
                    frames,
                    pace: Pace {
                        speed: (speed as u32).clamp(SPEED_RANGE.0, SPEED_RANGE.1),
                        ..old.pace
                    },
                    ..old.clone()
                };
                if edge == Edge::In {
                    new.start.0 += d;
                }
                // 반올림으로 원본 끝을 넘으면 속도를 조금 늦춘다.
                let (_, length) = sources(old.asset).ok_or(EditError::UnknownAsset(old.asset))?;
                while new.pace.speed > SPEED_RANGE.0 && new.source_out(rate) > length {
                    new.pace.speed -= 1;
                }
                *seq.track_mut(track).expect("found").clip_mut(*id).expect("found") = new;
            }
            Ok(())
        })
    }
}

/// 클립 ▸ 비디오 옵션 ▸ 프레임 고정 옵션…의 고정할 프레임(FilmCraft `clip.frameHoldOptions`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HoldOn {
    /// 클립의 시작 프레임.
    In,
    /// 클립의 끝 프레임.
    Out,
    /// 재생 헤드의 프레임(클립 밖이면 가까운 끝).
    Playhead(SeqFrame),
    /// 이 원본 시각(원본 타임코드).
    Source(Tick),
}

impl Sequence {
    /// 프레임 고정 옵션: 고른 영상 클립이 `hold`의 한 장을 클립 내내 보이게 하거나(`None`이면) 고정을 푼다. 고정할
    /// 프레임은 고정하지 않았을 때 그 자리에 보이는 원본 프레임이다. `source`는 원본의 프레임 레이트와 길이.
    pub fn frame_hold_options(
        &mut self,
        clips: &[ClipId],
        hold: Option<HoldOn>,
        source: &dyn Fn(AssetId) -> Option<(FrameRate, Tick)>,
    ) -> Result<(), EditError> {
        let rate = self.frame_rate();
        let targets: Vec<ClipId> = clips
            .iter()
            .copied()
            .filter(|id| {
                self.clip(*id)
                    .is_some_and(|(t, c)| t.kind == TrackKind::Video && c.graphic.is_none())
            })
            .collect();
        if targets.is_empty() {
            return Err(EditError::NothingSelected);
        }
        self.transaction(|seq| {
            let mut changed = false;
            for id in targets {
                let track = seq.track_of(id)?;
                seq.unlocked(track)?;
                let clip = seq.clip_copy(id)?;
                let mut free = clip.clone();
                free.pace.hold = None;
                let (source_rate, length) = source(clip.asset).ok_or(EditError::UnknownAsset(clip.asset))?;
                let wanted = match hold {
                    None => {
                        if free.remap.is_none() && free.source_out(rate) > length {
                            return Err(EditError::MediaTooShort);
                        }
                        None
                    }
                    Some(on) => {
                        let last = SeqFrame((clip.end().0 - 1).max(clip.start.0));
                        let at = match on {
                            HoldOn::In => free.source_at(clip.start, rate),
                            HoldOn::Out => free.source_at(last, rate),
                            HoldOn::Playhead(at) => free.source_at(SeqFrame(at.0.clamp(clip.start.0, last.0)), rate),
                            HoldOn::Source(at) => at,
                        };
                        // 원본 프레임 격자에 맞추고 원본 안에 둔다.
                        let frame = source_rate
                            .tick_to_frame(at)
                            .clamp(0, (source_rate.tick_to_frame(length) - 1).max(0));
                        Some(source_rate.frame_to_tick(frame))
                    }
                };
                if clip.pace.hold != wanted {
                    let t = seq.track_mut(track).expect("found");
                    t.clip_mut(id).expect("found").pace.hold = wanted;
                    changed = true;
                }
            }
            if changed { Ok(()) } else { Err(EditError::Unchanged) }
        })
    }

    /// 프레임 고정 추가: 재생 헤드 `at`이 안에 있는 영상 클립들을 `at`에서 나누고(클립 시작이면 나누지
    /// 않는다), 그 뒤쪽 조각이 `at`의 한 장을 끝까지 보인다. 연결된 소리는 그대로 이어진다. 고정한 조각들을
    /// 돌려준다.
    pub fn add_frame_hold(&mut self, clips: &[ClipId], at: SeqFrame, ids: &mut Ids) -> Result<Vec<ClipId>, EditError> {
        let rate = self.frame_rate();
        let targets: Vec<ClipId> = clips
            .iter()
            .copied()
            .filter(|id| {
                self.clip(*id)
                    .is_some_and(|(t, c)| t.kind == TrackKind::Video && c.contains(at))
            })
            .collect();
        if targets.is_empty() {
            return Err(EditError::NoVideoClipAt);
        }
        self.transaction(|seq| {
            let mut held = Vec::new();
            for id in targets {
                let track = seq.track_of(id)?;
                seq.unlocked(track)?;
                let clip = seq.clip_copy(id)?;
                let hold = clip.source_at(at, rate);
                let t = seq.track_mut(track).expect("found");
                let target = if clip.start < at {
                    let right = t
                        .split(at, rate, ids, &mut LinkMap::default())
                        .expect("inside the clip");
                    // 소리는 나누지 않으므로 고정한 조각은 연결을 갖지 않는다.
                    t.clip_mut(right).expect("just made").link = None;
                    right
                } else {
                    id
                };
                let c = t.clip_mut(target).expect("found");
                c.source_in = hold;
                c.pace = Pace {
                    hold: Some(hold),
                    ..Pace::default()
                };
                c.remap = None;
                held.push(target);
            }
            Ok(held)
        })
    }

    /// 프레임 고정 세그먼트 삽입: 재생 헤드 `at`의 영상 클립을 `at`에서 나누고, 그 자리의 한 장을 2초 보이는
    /// 조각을 끼워 넣어 그 트랙과 동기화 잠금된 트랙의 뒤쪽을 민다. 끼운 조각은 원래 클립의 효과를 갖는다.
    pub fn insert_frame_hold_segment(
        &mut self,
        clip: ClipId,
        at: SeqFrame,
        ids: &mut Ids,
    ) -> Result<ClipId, EditError> {
        let rate = self.frame_rate();
        let (track, source) = match self.clip(clip) {
            Some((t, c)) if t.kind == TrackKind::Video && c.contains(at) => (t.id, c.clone()),
            _ => return Err(EditError::NoVideoClipAt),
        };
        self.unlocked(track)?;
        let frames = rate.units_to_frame(HOLD_SEGMENT_SECONDS * 1000, 1000).max(1);
        let hold = source.source_at(at, rate);
        let mut links = LinkMap::default();
        for t in self.ripple_tracks(&[track]) {
            let t = self.track_mut(t).expect("listed");
            t.split(at, rate, ids, &mut links);
            t.shift(at, frames);
        }
        self.captions_insert(at, frames);
        let id = ClipId(ids.fresh());
        self.track_mut(track).expect("found").place(Clip {
            id,
            start: at,
            frames,
            source_in: hold,
            link: None,
            pace: Pace {
                hold: Some(hold),
                ..Pace::default()
            },
            remap: None,
            ..source
        });
        Ok(id)
    }
}
