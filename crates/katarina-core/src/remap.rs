//! 시간 다시 매기기(프리미어의 효과 컨트롤 ▸ 시간 다시 매기기 ▸ 속도). FilmCraft에는 속도 칸만 있고 재생에는
//! 쓰이지 않아 프리미어처럼 만든다.
//!
//! 키프레임은 원본 시각에 붙는다(앞 구간의 속도를 바꿔도 같은 원본 프레임에 있다). 첫 키프레임 앞 구간과
//! 키프레임마다 그 뒤 구간에 속도가 하나씩 있다. 키프레임에 속도 전환이 있으면 그 키프레임부터 `ramp` 클립
//! 프레임 동안 앞 속도에서 뒤 속도로 고르게 바뀐다(다음 키프레임 전에 다 바뀌지 못하면 그 사이에 맞춘다).
//!
//! ```text
//!  200%          ╱‾‾‾‾‾‾‾‾‾‾‾‾╲
//!  100% ‾‾‾‾‾‾‾‾╱              ╲‾‾‾‾‾   ← 속도
//!               ◆ 전환 12프레임  ◆ 전환
//! ```
//!
//! - 구간의 속도나 전환을 바꾸거나 키프레임을 빼면 클립은 같은 원본 끝까지 보이도록 길이가 바뀐다. 뒤 클립은
//!   덮지 않고(그 앞까지만 늘어나고 나머지는 잘린다), 짧아지면 빈 곳이 생긴다(프리미어와 같다).
//! - 영상 클립에만 쓰고 소리는 그대로다(프리미어와 같다). 속도/지속 시간을 바꾼 클립에는 쓸 수 없고, 쓰는
//!   클립은 속도/지속 시간을 바꿀 수 없다.
//! - 미리보기와 내보내기는 클립을 속도가 같은 조각([`Run`])으로 나눠 읽는다. 속도가 바뀌는 곳은 몇 프레임씩
//!   나눈다.

use serde::{Deserialize, Serialize};

use crate::edit::{EditError, SourceLength};
use crate::model::ClipId;
use crate::speed::{FULL_SPEED, SPEED_RANGE};
use crate::time::{FrameRate, SeqFrame, Tick};
use crate::timeline::{Clip, Sequence, TrackKind};

/// 속도 전환의 최대 길이(클립 프레임).
pub const MAX_RAMP: i64 = 600;

/// 속도가 바뀌는 곳을 나누는 조각의 최대 길이(프레임). 조각 안은 곧게 읽어 원본 프레임이 반 프레임 안쪽으로 맞는다.
const RAMP_STEP: i64 = 4;

/// 클립의 시간 다시 매기기.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Remap {
    /// 첫 키프레임 앞 구간의 속도(0.01% 단위).
    pub speed: u32,
    /// 키프레임(원본 시각 순서). 없으면 클립 내내 `speed`다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<SpeedKey>,
}

/// 시간 다시 매기기의 키프레임.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeedKey {
    /// 원본 시각.
    pub at: Tick,
    /// 이 키프레임 뒤 구간의 속도(0.01% 단위).
    pub speed: u32,
    /// 앞 속도에서 이 속도로 바뀌는 클립 프레임 수(0이면 바로 바뀐다).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub ramp: i64,
}

fn is_zero(v: &i64) -> bool {
    *v == 0
}

/// 속도가 같은 클립 시간 `[from, to)`(클립 시작부터의 프레임): 그 속도와 `from`에 보이는 원본 시각.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub from: i64,
    pub to: i64,
    /// 0.01% 단위.
    pub speed: u32,
    pub source: Tick,
}

/// 클립 시간(프레임)과 원본 시각(틱)을 잇는 조각: `s(t) = s0 + v·(t − t0) + a·(t − t0)²/2`.
#[derive(Clone, Copy, Debug)]
struct Piece {
    t0: f64,
    s0: f64,
    v: f64,
    a: f64,
}

impl Piece {
    fn source(&self, t: f64) -> f64 {
        let d = t - self.t0;
        self.s0 + self.v * d + self.a * d * d / 2.0
    }

    fn time(&self, s: f64) -> f64 {
        let d = s - self.s0;
        if self.a == 0.0 {
            self.t0 + d / self.v
        } else {
            self.t0 + ((self.v * self.v + 2.0 * self.a * d).max(0.0).sqrt() - self.v) / self.a
        }
    }
}

fn tick_per_frame(rate: FrameRate) -> f64 {
    rate.frame_to_tick(1).0 as f64
}

impl Remap {
    /// 시계를 켠 것: 원본 시각 `at`에 키프레임 하나, 양쪽 100%.
    pub fn new(at: Tick) -> Remap {
        Remap {
            speed: FULL_SPEED,
            keys: vec![SpeedKey {
                at,
                speed: FULL_SPEED,
                ramp: 0,
            }],
        }
    }

    /// 속도가 범위 안이고, 키프레임이 시각 순서로 겹치지 않고, 전환 길이가 범위 안인지.
    pub fn is_valid(&self) -> bool {
        let speed = |s: u32| (SPEED_RANGE.0..=SPEED_RANGE.1).contains(&s);
        speed(self.speed)
            && self
                .keys
                .iter()
                .all(|k| speed(k.speed) && (0..=MAX_RAMP).contains(&k.ramp))
            && self.keys.windows(2).all(|w| w[0].at < w[1].at)
    }

    /// 원본 시각 `at`이 든 구간의 번호: 0은 첫 키프레임 앞, `i`는 `i`번째 키프레임 뒤(키프레임 자리는 그 뒤 구간).
    pub fn segment_at(&self, at: Tick) -> usize {
        self.keys.partition_point(|k| k.at <= at)
    }

    /// 구간의 속도(0.01% 단위). 없는 구간이면 마지막 구간의 속도.
    pub fn segment_speed(&self, segment: usize) -> u32 {
        match segment.min(self.keys.len()) {
            0 => self.speed,
            i => self.keys[i - 1].speed,
        }
    }

    /// `source_in`에서 시작하는 조각들(클립 시간 순서). `tpf`는 한 프레임의 틱.
    fn pieces(&self, source_in: Tick, tpf: f64) -> Vec<Piece> {
        let v = |speed: u32| f64::from(speed) / f64::from(FULL_SPEED) * tpf;
        // 원본 축의 영역: (시작, 끝, 시작의 속도, 클립 시간에 대한 가속도).
        let mut regions: Vec<(f64, f64, f64, f64)> = Vec::new();
        let (mut from, mut prev) = (f64::NEG_INFINITY, v(self.speed));
        for (i, k) in self.keys.iter().enumerate() {
            let at = k.at.0 as f64;
            regions.push((from, at, prev, 0.0));
            from = at;
            let speed = v(k.speed);
            if k.ramp > 0 && speed != prev {
                let next = self.keys.get(i + 1).map_or(f64::INFINITY, |n| n.at.0 as f64);
                let frames = (k.ramp as f64).min(2.0 * (next - at) / (prev + speed));
                let end = at + frames * (prev + speed) / 2.0;
                regions.push((at, end, prev, (speed - prev) / frames));
                from = end;
            }
            prev = speed;
        }
        regions.push((from, f64::INFINITY, prev, 0.0));
        let (mut t, mut s) = (0.0, source_in.0 as f64);
        let mut pieces = Vec::new();
        for (start, end, v0, a) in regions {
            if end <= s {
                continue;
            }
            let v = if a == 0.0 {
                v0
            } else {
                (v0 * v0 + 2.0 * a * (s - start)).max(0.0).sqrt()
            };
            let piece = Piece { t0: t, s0: s, v, a };
            pieces.push(piece);
            if end.is_infinite() {
                break;
            }
            t = piece.time(end);
            s = end;
        }
        pieces
    }

    /// 클립 시간 `t`(클립 시작부터의 프레임, 소수 가능)에 보이는 원본 시각. 클립 앞은 첫 속도로 곧게 잇는다.
    pub fn source_at(&self, source_in: Tick, t: f64, rate: FrameRate) -> Tick {
        let pieces = self.pieces(source_in, tick_per_frame(rate));
        let p = pieces.iter().rev().find(|p| p.t0 <= t).unwrap_or(&pieces[0]);
        let s = if t < p.t0 { p.s0 + p.v * (t - p.t0) } else { p.source(t) };
        Tick(s.round() as i64)
    }

    /// 클립 머리를 `frames`프레임 앞으로 늘릴 때의 새 `source_in`: 늘린 곳도 그 원본 구간의 속도로 읽으므로, 새
    /// 시작에서 `source_in`까지가 `frames`프레임이 되는 원본 시각(가장 가까운 틱).
    pub fn source_before(&self, source_in: Tick, frames: f64, rate: FrameRate) -> Tick {
        let fastest = self.keys.iter().map(|k| k.speed).fold(self.speed, u32::max);
        let reach = (frames * tick_per_frame(rate) * f64::from(fastest) / f64::from(FULL_SPEED)).ceil() as i64 + 1;
        // 앞으로 갈수록 `source_in`까지의 시간이 늘어난다: 그 시간이 `frames` 이상인 가장 늦은 시작을 찾는다.
        let length = |from: i64| self.time_of(Tick(from), source_in, rate);
        let (mut lo, mut hi) = (source_in.0 - reach, source_in.0);
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            if length(mid) >= frames { lo = mid } else { hi = mid }
        }
        if (length(hi) - frames).abs() < (length(lo) - frames).abs() {
            Tick(hi)
        } else {
            Tick(lo)
        }
    }

    /// 원본 시각 `at`이 보이는 클립 시간(프레임, 소수).
    pub fn time_of(&self, source_in: Tick, at: Tick, rate: FrameRate) -> f64 {
        let pieces = self.pieces(source_in, tick_per_frame(rate));
        let s = at.0 as f64;
        let p = pieces.iter().rev().find(|p| p.s0 <= s).unwrap_or(&pieces[0]);
        if s < p.s0 { p.t0 + (s - p.s0) / p.v } else { p.time(s) }
    }

    /// 클립 시간 `[0, frames)`를 속도가 같은 조각들로 나눈다. 속도가 바뀌는 곳은 [`RAMP_STEP`]프레임 이하씩이고, 그
    /// 조각의 속도는 처음과 끝의 원본 시각이 맞게 고른다.
    pub fn runs(&self, source_in: Tick, frames: i64, rate: FrameRate) -> Vec<Run> {
        let tpf = tick_per_frame(rate);
        let pieces = self.pieces(source_in, tpf);
        let source = |t: i64| {
            let t = t as f64;
            let p = pieces.iter().rev().find(|p| p.t0 <= t).unwrap_or(&pieces[0]);
            if t < p.t0 { p.s0 + p.v * (t - p.t0) } else { p.source(t) }
        };
        let speed = |v: f64| ((v / tpf * f64::from(FULL_SPEED)).round() as u32).clamp(SPEED_RANGE.0, SPEED_RANGE.1);
        // 곧은 조각이 온전히 덮는 프레임들: (첫 프레임, 끝 프레임, 속도).
        let mut steady: Vec<(i64, i64, u32)> = Vec::new();
        for (i, p) in pieces.iter().enumerate() {
            if p.a != 0.0 {
                continue;
            }
            let end = pieces.get(i + 1).map_or(frames as f64, |n| n.t0.min(frames as f64));
            let (from, to) = (p.t0.ceil() as i64, end.floor() as i64);
            if from < to {
                steady.push((from.max(0), to.min(frames), speed(p.v)));
            }
        }
        let mut runs = Vec::new();
        let mut at = 0;
        let push_steps = |runs: &mut Vec<Run>, from: i64, to: i64| {
            let mut f = from;
            while f < to {
                let n = (to - f).min(RAMP_STEP);
                let (a, b) = (source(f), source(f + n));
                runs.push(Run {
                    from: f,
                    to: f + n,
                    speed: speed((b - a) / n as f64),
                    source: Tick(a.round() as i64),
                });
                f += n;
            }
        };
        for (from, to, v) in steady.into_iter().filter(|(f, t, _)| f < t) {
            push_steps(&mut runs, at, from);
            runs.push(Run {
                from,
                to,
                speed: v,
                source: Tick(source(from).round() as i64),
            });
            at = to;
        }
        push_steps(&mut runs, at, frames);
        runs
    }
}

impl Clip {
    /// 재생 헤드 `at`(클립 안으로 맞춘다)에 보이는 시간 다시 매기기 키프레임의 번호. 키프레임은 원본 시각에 붙어
    /// 프레임 사이에 놓일 수 있으므로, 그 키프레임이 보이는 프레임([`Clip::key_frame`])으로 찾는다.
    pub fn remap_key_at(&self, at: SeqFrame, rate: FrameRate) -> Option<usize> {
        let last = (self.end().0 - 1).max(self.start.0);
        let at = SeqFrame(at.0.clamp(self.start.0, last));
        let remap = self.remap.as_ref()?;
        remap.keys.iter().position(|k| self.key_frame(k.at, rate) == at)
    }

    /// 시간 다시 매기기를 쓰는 클립의 클립 시간 `t`(클립 시작부터의 프레임)가 든 조각. 클립 밖은 가장 가까운 조각.
    pub fn remap_run(&self, t: i64, rate: FrameRate) -> Option<Run> {
        let runs = self.remap.as_ref()?.runs(self.source_in, self.frames, rate);
        runs.iter().rev().find(|r| r.from <= t).or(runs.first()).copied()
    }
}

impl Sequence {
    /// 시간 다시 매기기의 시계: 켜면 재생 헤드 `at`(클립 안으로 맞춘다)에 첫 키프레임을 넣고, 끄면 속도 100%로
    /// 돌아간다(같은 원본 끝까지 보이게 길이가 바뀐다).
    pub fn toggle_remap(&mut self, clip: ClipId, at: SeqFrame, sources: SourceLength<'_>) -> Result<(), EditError> {
        self.change_remap(clip, sources, |c, rate| {
            c.remap = match c.remap {
                Some(_) => None,
                None => Some(Remap::new(c.key_time(at, rate))),
            };
            Ok(())
        })
    }

    /// 시간 다시 매기기의 `at` 키프레임을 넣거나 뺀다. 넣은 키프레임 뒤의 속도는 그 자리의 속도다.
    pub fn toggle_remap_key(&mut self, clip: ClipId, at: SeqFrame, sources: SourceLength<'_>) -> Result<(), EditError> {
        self.change_remap(clip, sources, |c, rate| {
            let s = c.key_time(at, rate);
            let found = c.remap_key_at(at, rate);
            let remap = c.remap.as_mut().ok_or(EditError::NotAnimated)?;
            match found {
                Some(i) => {
                    remap.keys.remove(i);
                }
                None => {
                    let i = remap.segment_at(s);
                    let speed = remap.segment_speed(i);
                    remap.keys.insert(i, SpeedKey { at: s, speed, ramp: 0 });
                }
            }
            Ok(())
        })
    }

    /// 구간([`Remap::segment_at`])의 속도를 바꾼다(0.01% 단위).
    pub fn set_remap_speed(
        &mut self,
        clip: ClipId,
        segment: usize,
        speed: u32,
        sources: SourceLength<'_>,
    ) -> Result<(), EditError> {
        if !(SPEED_RANGE.0..=SPEED_RANGE.1).contains(&speed) {
            return Err(EditError::BadSpeed);
        }
        self.change_remap(clip, sources, |c, _| {
            let remap = c.remap.as_mut().ok_or(EditError::NotAnimated)?;
            match segment {
                0 => remap.speed = speed,
                i => remap.keys.get_mut(i - 1).ok_or(EditError::NoKeyframe)?.speed = speed,
            }
            Ok(())
        })
    }

    /// 재생 헤드 `at`의 키프레임의 속도 전환 길이(클립 프레임, 0이면 바로 바뀐다)를 바꾼다.
    pub fn set_remap_ramp(
        &mut self,
        clip: ClipId,
        at: SeqFrame,
        ramp: i64,
        sources: SourceLength<'_>,
    ) -> Result<(), EditError> {
        self.change_remap(clip, sources, |c, rate| {
            let found = c.remap_key_at(at, rate);
            let remap = c.remap.as_mut().ok_or(EditError::NotAnimated)?;
            let key = found.and_then(|i| remap.keys.get_mut(i)).ok_or(EditError::NoKeyframe)?;
            key.ramp = ramp.clamp(0, MAX_RAMP);
            Ok(())
        })
    }

    /// 클립의 시간 다시 매기기를 `f`로 바꾸고, 같은 원본 끝까지 보이게 길이를 맞춘다(다음 클립 앞까지만 늘어나고,
    /// 반올림으로 원본 끝을 넘으면 줄인다). 속도/지속 시간을 바꾼 클립, 그래픽, 소리 클립이면 거부한다.
    fn change_remap(
        &mut self,
        clip: ClipId,
        sources: SourceLength<'_>,
        f: impl FnOnce(&mut Clip, FrameRate) -> Result<(), EditError>,
    ) -> Result<(), EditError> {
        let rate = self.frame_rate();
        let track = self.track_of(clip)?;
        self.unlocked(track)?;
        let t = self.track(track).expect("found");
        let old = t.clip(clip).ok_or(EditError::ClipNotFound(clip))?.clone();
        if t.kind != TrackKind::Video || !old.pace.is_normal() || old.graphic.is_some() {
            return Err(EditError::NotRemappable);
        }
        let next = t
            .clips()
            .iter()
            .filter(|c| c.start >= old.end() && c.id != clip)
            .map(|c| c.start.0)
            .min();
        let mut new = old.clone();
        f(&mut new, rate)?;
        if new == old {
            return Err(EditError::Unchanged);
        }
        let end = old.source_out(rate);
        let frames = match &new.remap {
            Some(r) => r.time_of(new.source_in, end, rate),
            None => (end.0 - new.source_in.0) as f64 / tick_per_frame(rate),
        };
        new.frames = (frames.round() as i64).max(1);
        if let Some(next) = next {
            new.frames = new.frames.min(next - new.start.0);
        }
        let length = sources(old.asset).ok_or(EditError::UnknownAsset(old.asset))?;
        while new.frames > 1 && new.source_out(rate) > length {
            new.frames -= 1;
        }
        *self.track_mut(track).expect("found").clip_mut(clip).expect("found") = new;
        self.settle_transitions();
        Ok(())
    }
}
