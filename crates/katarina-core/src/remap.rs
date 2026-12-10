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
//! 키프레임에는 프리미어처럼 **정지 구간**(그 장에 멈춰 있는 프레임 수)이나 **거꾸로 재생**(100%로 그만큼
//! 되돌아갔다가 100%로 다시 와서 잇는다)을 둘 수 있고, 속도 전환은 **곡선**(느리게 시작해 느리게 끝난다)으로
//! 바꿀 수 있다. 거꾸로 재생은 앞 키프레임(없으면 원본의 처음)을 넘어가지 않는다.
//!
//! ```text
//!  원본 ↑            ╱        원본 ↑      ╱╲    ╱
//!       │      ____╱               │     ╱  ╲  ╱
//!       │     ╱ 정지               │    ╱    ╲╱ 거꾸로 갔다가 다시
//!       └────◆──────→ 클립 시간    └───◆────────→ 클립 시간
//! ```
//!
//! - 구간의 속도나 전환을 바꾸거나 키프레임을 빼면 클립은 같은 원본 끝까지 보이도록 길이가 바뀐다.
//! - 클립 머리를 줄이거나 클립을 자른 자리가 정지 구간이나 거꾸로 재생 안이면 남은 만큼만 남는다. 머리 앞으로
//!   나간 것은 없어지고, 머리를 다시 늘려도 돌아오지 않는다(머리를 옮겨도 뒤의 장들은 제자리에 있다). 뒤 클립은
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

/// 정지 구간과 거꾸로 재생의 최대 길이(클립 프레임).
pub const MAX_PAUSE: i64 = 18_000;

/// 곡선 속도 전환을 나누는 조각 수: 조각마다 속도가 고르게 바뀐다.
const EASE_STEPS: usize = 8;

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
    /// 속도 전환의 곡선(0–100): 0이면 속도가 고르게 바뀌고, 클수록 느리게 시작해 느리게 끝난다.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub ease: u8,
    /// 정지 구간: 이 키프레임의 장에 멈춰 있는 클립 프레임 수(0이면 없다).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub hold: i64,
    /// 거꾸로 재생: 이 키프레임에서 100%로 되돌아가는 클립 프레임 수(0이면 없다). 그만큼 100%로 다시 와서 뒤
    /// 구간을 잇는다. 앞 키프레임과 원본의 처음을 넘지 않고, 정지 구간과 함께 쓰지 않는다.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub reverse: i64,
}

impl SpeedKey {
    /// 원본 시각 `at`의 키프레임: 뒤 구간의 속도가 `speed`이고 속도 전환·정지·거꾸로 재생은 없다.
    pub fn new(at: Tick, speed: u32) -> Self {
        Self {
            at,
            speed,
            ramp: 0,
            ease: 0,
            hold: 0,
            reverse: 0,
        }
    }
}

/// 키프레임 하나에 하는 일([`Sequence::set_remap_key`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemapKeyChange {
    /// 정지 구간의 길이(클립 프레임, 0이면 없앤다). 거꾸로 재생은 없어진다.
    Hold(i64),
    /// 거꾸로 재생의 길이(클립 프레임, 0이면 없앤다). 정지 구간은 없어진다.
    Reverse(i64),
    /// 속도 전환의 곡선(0–100).
    Ease(u8),
}

fn is_zero(v: &i64) -> bool {
    *v == 0
}

fn is_zero_u8(v: &u8) -> bool {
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
    /// 거꾸로 읽는다(`source`에서 앞으로).
    pub reverse: bool,
    /// `source`의 한 장에 멈춰 있다.
    pub hold: bool,
}

/// 클립 시간(프레임)과 원본 시각(틱)을 잇는 조각: `s(t) = s0 + v·(t − t0) + a·(t − t0)²/2`.
#[derive(Clone, Copy, Debug)]
struct Piece {
    t0: f64,
    s0: f64,
    v: f64,
    a: f64,
}

/// 클립 시간에 따른 조각들(시간 순서)과 키프레임마다의 자리.
struct Shape {
    pieces: Vec<Piece>,
    /// 키프레임마다 (보이는 클립 시간, 정지·거꾸로 재생이 끝나는 시간, 속도 전환이 끝나는 시간). 클립 머리보다 앞의
    /// 키프레임은 `None`.
    keys: Vec<Option<(f64, f64, f64)>>,
    /// 클립 머리 앞을 잇는 속도(프레임마다의 틱).
    lead: f64,
}

impl Shape {
    /// 조각 `i`가 끝나는 클립 시간.
    fn end(&self, i: usize) -> f64 {
        self.pieces.get(i + 1).map_or(f64::INFINITY, |n| n.t0)
    }

    /// 조각 `i`가 원본 시각 `s`를 보이는 클립 시간.
    fn time_in(&self, i: usize, s: f64) -> Option<f64> {
        const NEAR: f64 = 1e-6;
        let p = &self.pieces[i];
        let end = self.end(i);
        if p.v == 0.0 && p.a == 0.0 {
            return ((s - p.s0).abs() <= NEAR).then_some(p.t0);
        }
        let last = if end.is_finite() {
            p.source(end)
        } else {
            f64::INFINITY.copysign(p.v)
        };
        (p.s0.min(last) - NEAR <= s && s <= p.s0.max(last) + NEAR).then(|| p.time(s).clamp(p.t0, end))
    }

    /// 원본 시각 `s`가 처음(`last`면 마지막으로) 보이는 클립 시간. 정지 구간에서는 그 처음(끝)이다. 클립 머리보다
    /// 앞의 원본은 머리 앞을 곧게 이은 시간(음수)이다.
    fn time_of(&self, s: f64, last: bool) -> f64 {
        let n = self.pieces.len();
        let found = if last {
            (0..n).rev().find_map(|i| {
                let stopped = self.pieces[i].v == 0.0 && self.pieces[i].a == 0.0;
                self.time_in(i, s).map(|t| if stopped { self.end(i) } else { t })
            })
        } else {
            (0..n).find_map(|i| self.time_in(i, s))
        };
        found.unwrap_or_else(|| (s - self.pieces[0].s0) / self.lead)
    }

    /// 클립 시간 `t`에 보이는 원본 시각(클립 앞은 곧게 잇는다).
    fn source_at(&self, t: f64) -> f64 {
        match self.pieces.iter().rev().find(|p| p.t0 <= t) {
            Some(p) => p.source(t),
            None => self.pieces[0].s0 + self.lead * t,
        }
    }
}

/// 곡선 `ease`(0–100)의 속도 전환이 `u`(0–1)만큼 지났을 때 바뀐 정도(0–1).
fn eased(ease: u8, u: f64) -> f64 {
    let smooth = u * u * (3.0 - 2.0 * u);
    u + (smooth - u) * f64::from(ease.min(100)) / 100.0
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
            keys: vec![SpeedKey::new(at, FULL_SPEED)],
        }
    }

    /// 속도가 범위 안이고, 키프레임이 시각 순서로 겹치지 않고, 전환·정지·거꾸로 재생의 길이가 범위 안인지(정지와
    /// 거꾸로 재생은 한 키프레임에 하나만).
    pub fn is_valid(&self) -> bool {
        let speed = |s: u32| (SPEED_RANGE.0..=SPEED_RANGE.1).contains(&s);
        let pause = |n: i64| (0..=MAX_PAUSE).contains(&n);
        speed(self.speed)
            && self.keys.iter().all(|k| {
                speed(k.speed)
                    && (0..=MAX_RAMP).contains(&k.ramp)
                    && k.ease <= 100
                    && pause(k.hold)
                    && pause(k.reverse)
                    && (k.hold == 0 || k.reverse == 0)
            })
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

    /// `i`번째 키프레임이 거꾸로 갈 수 있는 클립 프레임 수: 앞 키프레임 바로 뒤(없으면 원본의 처음)까지.
    fn reverse_room(&self, i: usize, tpf: f64) -> i64 {
        let floor = i.checked_sub(1).map_or(0, |p| self.keys[p].at.0 + 1);
        (((self.keys[i].at.0 - floor) as f64 / tpf).floor() as i64).max(0)
    }

    /// `key`번째 키프레임에 둘 수 있는 가장 긴 거꾸로 재생(클립 프레임): 앞 키프레임과 원본의 처음을 넘지 않는다.
    pub fn reverse_limit(&self, key: usize, rate: FrameRate) -> i64 {
        match self.keys.get(key) {
            Some(_) => self.reverse_room(key, tick_per_frame(rate)).min(MAX_PAUSE),
            None => 0,
        }
    }

    /// 정지 구간과 거꾸로 재생을 뺀 것.
    fn without_pauses(&self) -> Remap {
        let mut plain = self.clone();
        for k in &mut plain.keys {
            (k.hold, k.reverse) = (0, 0);
        }
        plain
    }

    /// `i`번째 키프레임의 속도 전환이 실제로 걸리는 클립 프레임 수: 앞뒤 속도가 같으면 0이고, 다음 키프레임 전에
    /// 끝난다. `tpf`는 한 프레임의 틱.
    fn ramp_frames(&self, i: usize, tpf: f64) -> f64 {
        let v = |speed: u32| f64::from(speed) / f64::from(FULL_SPEED) * tpf;
        let k = &self.keys[i];
        let (prev, speed) = (v(self.segment_speed(i)), v(k.speed));
        if k.ramp <= 0 || speed == prev {
            return 0.0;
        }
        let next = self.keys.get(i + 1).map_or(f64::INFINITY, |n| n.at.0 as f64);
        (k.ramp as f64).min(2.0 * (next - k.at.0 as f64) / (prev + speed))
    }

    /// 키프레임마다 그것이 보이는 클립 시간, 그 정지 구간이나 거꾸로 재생이 끝나는 시간, 그 속도 전환이 끝나는
    /// 시간(프레임, 소수. 없는 것은 앞의 시간과 같다). 타임라인의 속도 선이 키프레임을 그리는 자리다.
    pub fn key_spans(&self, source_in: Tick, rate: FrameRate) -> Vec<(f64, f64, f64)> {
        let tpf = tick_per_frame(rate);
        let shape = self.shape(source_in, tpf);
        (0..self.keys.len())
            .map(|i| {
                shape.keys[i].unwrap_or_else(|| {
                    // 머리보다 앞의 키프레임: 정지·거꾸로 재생은 보이지 않는다.
                    let at = shape.time_of(self.keys[i].at.0 as f64, false);
                    (at, at, at + self.ramp_frames(i, tpf))
                })
            })
            .collect()
    }

    /// 클립 시간 `t`(프레임, 소수)의 속도(0.01% 단위, 속도 전환 중에는 그 사이 값). 거꾸로 재생 중에도 양수이고,
    /// 정지 구간에서는 0이다.
    pub fn speed_at(&self, source_in: Tick, t: f64, rate: FrameRate) -> f64 {
        let tpf = tick_per_frame(rate);
        let pieces = self.shape(source_in, tpf).pieces;
        let p = pieces.iter().rev().find(|p| p.t0 <= t).unwrap_or(&pieces[0]);
        (p.v + p.a * (t - p.t0).max(0.0)).abs() / tpf * f64::from(FULL_SPEED)
    }

    /// 클립 시간 `[0, frames]`의 속도를 잇는 꺾은선의 점들: (클립 시간, 속도(0.01% 단위)). 속도가 바로 바뀌는
    /// 곳에는 같은 시간의 점이 둘 있다. 거꾸로 재생 중에도 양수이고, 정지 구간에서는 0이다.
    pub fn speed_line(&self, source_in: Tick, frames: i64, rate: FrameRate) -> Vec<(f64, f64)> {
        let tpf = tick_per_frame(rate);
        let pieces = self.shape(source_in, tpf).pieces;
        let speed = |v: f64| v.abs() / tpf * f64::from(FULL_SPEED);
        let mut points = Vec::new();
        for (i, p) in pieces.iter().enumerate() {
            let end = pieces.get(i + 1).map_or(frames as f64, |n| n.t0.min(frames as f64));
            if p.t0 >= end {
                continue;
            }
            points.push((p.t0, speed(p.v)));
            points.push((end, speed(p.v + p.a * (end - p.t0))));
        }
        points
    }

    /// `source_in`에서 시작하는 조각들과 키프레임의 자리. `tpf`는 한 프레임의 틱.
    fn shape(&self, source_in: Tick, tpf: f64) -> Shape {
        let v = |speed: u32| f64::from(speed) / f64::from(FULL_SPEED) * tpf;
        let (mut t, mut s) = (0.0, source_in.0 as f64);
        let mut pieces: Vec<Piece> = Vec::new();
        let mut keys = vec![None; self.keys.len()];
        let mut lead: Option<f64> = None;
        // 원본 구간 `[start, end)`를 `v0`에서 클립 시간에 대한 가속도 `a`로 지난다(머리보다 앞이면 건너뛴다).
        let travel = |pieces: &mut Vec<Piece>, t: &mut f64, s: &mut f64, (start, end): (f64, f64), v0: f64, a: f64| {
            if end <= *s {
                return;
            }
            let v = if a == 0.0 {
                v0
            } else {
                (v0 * v0 + 2.0 * a * (*s - start)).max(0.0).sqrt()
            };
            let piece = Piece { t0: *t, s0: *s, v, a };
            pieces.push(piece);
            if end.is_finite() {
                *t = piece.time(end);
                *s = end;
            }
        };
        let (mut from, mut prev) = (f64::NEG_INFINITY, v(self.speed));
        for (i, k) in self.keys.iter().enumerate() {
            let at = k.at.0 as f64;
            travel(&mut pieces, &mut t, &mut s, (from, at), prev, 0.0);
            from = at;
            // 머리보다 앞의 키프레임은 정지·거꾸로 재생을 하지 않는다(키프레임과 머리는 틱에 놓인다).
            let reached = s - at < 0.5;
            let shown = t;
            if reached {
                s = at;
                let back = k.reverse.min(self.reverse_room(i, tpf)) as f64;
                if pieces.is_empty() {
                    lead = Some(prev);
                }
                if back > 0.0 {
                    pieces.push(Piece {
                        t0: t,
                        s0: s,
                        v: -tpf,
                        a: 0.0,
                    });
                    t += back;
                    pieces.push(Piece {
                        t0: t,
                        s0: at - back * tpf,
                        v: tpf,
                        a: 0.0,
                    });
                    t += back;
                }
                if k.hold > 0 {
                    pieces.push(Piece {
                        t0: t,
                        s0: s,
                        v: 0.0,
                        a: 0.0,
                    });
                    t += k.hold as f64;
                }
            }
            let paused = t;
            let speed = v(k.speed);
            let frames = self.ramp_frames(i, tpf);
            if frames > 0.0 {
                // 곡선이면 속도가 고르게 바뀌는 조각 여럿으로 나눈다(지나는 원본 길이는 곧은 전환과 같다).
                let steps = if k.ease == 0 { 1 } else { EASE_STEPS };
                let level = |j: usize| prev + (speed - prev) * eased(k.ease, j as f64 / steps as f64);
                let step = frames / steps as f64;
                for j in 0..steps {
                    let (v0, v1) = (level(j), level(j + 1));
                    let end = from + step * (v0 + v1) / 2.0;
                    travel(&mut pieces, &mut t, &mut s, (from, end), v0, (v1 - v0) / step);
                    from = end;
                }
            }
            if reached {
                keys[i] = Some((shown, paused, t));
            }
            prev = speed;
        }
        travel(&mut pieces, &mut t, &mut s, (from, f64::INFINITY), prev, 0.0);
        let lead = lead.filter(|_| pieces[0].v <= 0.0).unwrap_or(pieces[0].v);
        Shape { pieces, keys, lead }
    }

    /// 클립 시간 `t`(클립 시작부터의 프레임, 소수 가능)에 보이는 원본 시각. 클립 앞은 첫 속도로 곧게 잇는다.
    pub fn source_at(&self, source_in: Tick, t: f64, rate: FrameRate) -> Tick {
        let shape = self.shape(source_in, tick_per_frame(rate));
        Tick(shape.source_at(t).round() as i64)
    }

    /// 클립 머리를 `frames`프레임 앞으로 늘릴 때의 새 `source_in`: 늘린 곳도 그 원본 구간의 속도로 읽으므로, 새
    /// 시작에서 `source_in`까지가 `frames`프레임이 되는 원본 시각(가장 가까운 틱).
    pub fn source_before(&self, source_in: Tick, frames: f64, rate: FrameRate) -> Tick {
        let fastest = self.keys.iter().map(|k| k.speed).fold(self.speed, u32::max);
        let reach = (frames * tick_per_frame(rate) * f64::from(fastest) / f64::from(FULL_SPEED)).ceil() as i64 + 1;
        // 머리 앞의 정지 구간과 거꾸로 재생은 세지 않는다([`Remap::head_moved`]가 없앤다).
        let plain = self.without_pauses();
        // 앞으로 갈수록 `source_in`까지의 시간이 늘어난다: 그 시간이 `frames` 이상인 가장 늦은 시작을 찾는다.
        let length = |from: i64| plain.time_of(Tick(from), source_in, rate);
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

    /// 클립 머리를 `delta`프레임 옮긴(양수면 줄인다) 뒤의 `source_in`과 시간 다시 매기기. 뒤의 장들이 제자리에
    /// 있도록, 새 머리가 정지 구간이나 거꾸로 재생 안이면 남은 만큼만 남기고(거꾸로 재생은 머리에 100% 키프레임을
    /// 하나 넣어 잇는다), 머리 앞으로 나간 것과 머리를 늘려 다시 들어온 것은 없앤다.
    pub fn head_moved(&self, source_in: Tick, delta: i64, rate: FrameRate) -> (Tick, Remap) {
        let mut new = self.clone();
        if delta <= 0 {
            let to = match delta {
                0 => source_in,
                _ => self.source_before(source_in, -delta as f64, rate),
            };
            for k in new.keys.iter_mut().filter(|k| to <= k.at && k.at < source_in) {
                (k.hold, k.reverse) = (0, 0);
            }
            return (to, new);
        }
        let shape = self.shape(source_in, tick_per_frame(rate));
        let t = delta as f64;
        let mut to = Tick(shape.source_at(t).round() as i64);
        let mut head = None;
        for (i, span) in shape.keys.iter().enumerate() {
            let Some((shown, paused, _)) = *span else { continue };
            // 머리에 딱 놓인 키프레임은 정지·거꾸로 재생을 모두 보인다.
            if t <= shown {
                continue;
            }
            let k = &mut new.keys[i];
            let (hold, back) = (k.hold, (paused - shown) / 2.0);
            (k.hold, k.reverse) = (0, 0);
            if t >= paused {
                continue;
            }
            if hold > 0 {
                k.hold = (paused - t).round() as i64;
                to = k.at;
            } else {
                // 되돌아가는 중이면 남은 만큼 더 되돌아가고, 다시 오는 중이면 그대로 온다: 어느 쪽이든 100%로.
                to = Tick(to.0.min(k.at.0 - 1));
                let left = (back - (t - shown)).round().max(0.0) as i64;
                head = Some((
                    i,
                    SpeedKey {
                        reverse: left,
                        ..SpeedKey::new(to, FULL_SPEED)
                    },
                ));
            }
        }
        if let Some((i, key)) = head {
            new.keys.insert(i, key);
        }
        (to, new)
    }

    /// 클립 시간 `t`(프레임, 소수)가 정지 구간이나 거꾸로 재생 안(그 키프레임의 자리는 빼고)인지.
    pub fn pauses_at(&self, source_in: Tick, t: f64, rate: FrameRate) -> bool {
        let shape = self.shape(source_in, tick_per_frame(rate));
        let mut spans = shape.keys.iter().flatten();
        spans.any(|(shown, paused, _)| *shown < t && t < *paused)
    }

    /// 원본 시각 `at`이 처음 보이는 클립 시간(프레임, 소수). 정지 구간의 장이면 멈추기 시작하는 때다.
    pub fn time_of(&self, source_in: Tick, at: Tick, rate: FrameRate) -> f64 {
        self.shape(source_in, tick_per_frame(rate)).time_of(at.0 as f64, false)
    }

    /// 원본 시각 `at`이 마지막으로 보이는 클립 시간(프레임, 소수): 거꾸로 갔다가 다시 온 뒤, 정지 구간이 끝난 때.
    /// 클립이 그 원본까지 보이는 길이다.
    pub fn last_time_of(&self, source_in: Tick, at: Tick, rate: FrameRate) -> f64 {
        self.shape(source_in, tick_per_frame(rate)).time_of(at.0 as f64, true)
    }

    /// 클립 시간 `[0, frames)`를 속도가 같은 조각들로 나눈다. 속도가 바뀌는 곳은 [`RAMP_STEP`]프레임 이하씩이고, 그
    /// 조각의 속도는 처음과 끝의 원본 시각이 맞게 고른다. 거꾸로 재생과 정지 구간은 그렇게 읽는 조각이 된다.
    pub fn runs(&self, source_in: Tick, frames: i64, rate: FrameRate) -> Vec<Run> {
        let tpf = tick_per_frame(rate);
        let shape = self.shape(source_in, tpf);
        let pieces = &shape.pieces;
        let source = |t: i64| shape.source_at(t as f64);
        let speed = |v: f64| ((v / tpf * f64::from(FULL_SPEED)).round() as u32).clamp(SPEED_RANGE.0, SPEED_RANGE.1);
        // 곧은 조각이 온전히 덮는 프레임들: (첫 프레임, 끝 프레임, 프레임마다 가는 틱).
        let mut steady: Vec<(i64, i64, f64)> = Vec::new();
        for (i, p) in pieces.iter().enumerate() {
            if p.a != 0.0 {
                continue;
            }
            let end = pieces.get(i + 1).map_or(frames as f64, |n| n.t0.min(frames as f64));
            let (from, to) = (p.t0.ceil() as i64, end.floor() as i64);
            if from < to {
                steady.push((from.max(0), to.min(frames), p.v));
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
                    reverse: false,
                    hold: false,
                });
                f += n;
            }
        };
        for (from, to, v) in steady.into_iter().filter(|(f, t, _)| f < t) {
            push_steps(&mut runs, at, from);
            runs.push(Run {
                from,
                to,
                speed: if v == 0.0 { FULL_SPEED } else { speed(v.abs()) },
                source: Tick(source(from).round() as i64),
                reverse: v < 0.0,
                hold: v == 0.0,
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
            let t = (at.0 - c.start.0).clamp(0, c.frames - 1) as f64;
            let source_in = c.source_in;
            let remap = c.remap.as_mut().ok_or(EditError::NotAnimated)?;
            match found {
                Some(i) => {
                    remap.keys.remove(i);
                }
                // 정지 구간과 거꾸로 재생 안에는 키프레임을 두지 않는다(그 원본은 다른 프레임에도 보인다).
                None if remap.pauses_at(source_in, t, rate) || remap.keys.iter().any(|k| k.at == s) => {
                    return Err(EditError::Unchanged);
                }
                None => {
                    let i = remap.segment_at(s);
                    let speed = remap.segment_speed(i);
                    remap.keys.insert(i, SpeedKey::new(s, speed));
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

    /// 시간 다시 매기기의 `key`번째 키프레임에 정지 구간이나 거꾸로 재생을 두거나, 그 속도 전환의 곡선을 바꾼다.
    pub fn set_remap_key(
        &mut self,
        clip: ClipId,
        key: usize,
        change: RemapKeyChange,
        sources: SourceLength<'_>,
    ) -> Result<(), EditError> {
        self.change_remap(clip, sources, |c, rate| {
            let remap = c.remap.as_mut().ok_or(EditError::NotAnimated)?;
            let room = remap.reverse_limit(key, rate);
            let k = remap.keys.get_mut(key).ok_or(EditError::NoKeyframe)?;
            match change {
                RemapKeyChange::Hold(frames) => {
                    k.hold = frames.clamp(0, MAX_PAUSE);
                    if k.hold > 0 {
                        k.reverse = 0;
                    }
                }
                RemapKeyChange::Reverse(frames) => {
                    k.reverse = frames.clamp(0, room);
                    if k.reverse > 0 {
                        k.hold = 0;
                    }
                }
                RemapKeyChange::Ease(ease) => k.ease = ease.min(100),
            }
            Ok(())
        })
    }

    /// 시간 다시 매기기의 `key`번째 키프레임을 시퀀스 프레임 `to`에 보이게 옮긴다(속도 선에서 키프레임 끌기). 앞
    /// 구간이 그만큼 길어지거나 짧아지고 뒤 구간이 그만큼 바뀐다. 이웃 키프레임을 넘지 않고 클립 안에 남는다.
    pub fn move_remap_key(
        &mut self,
        clip: ClipId,
        key: usize,
        to: SeqFrame,
        sources: SourceLength<'_>,
    ) -> Result<(), EditError> {
        self.change_remap(clip, sources, |c, rate| {
            let tpf = tick_per_frame(rate);
            let remap = c.remap.as_ref().ok_or(EditError::NotAnimated)?;
            let at = remap.keys.get(key).ok_or(EditError::NoKeyframe)?.at;
            let here = remap.time_of(c.source_in, at, rate);
            let t = (to.0 - c.start.0).clamp(0, c.frames - 1) as f64;
            // 앞으로는 지금 그 프레임에 보이는 원본으로, 뒤로는 앞 구간의 속도로 더 읽은 원본으로(그래야 옮긴
            // 키프레임이 그 프레임에 보인다).
            let moved = if t <= here {
                remap.source_at(c.source_in, t, rate).0
            } else {
                let v = f64::from(remap.segment_speed(key)) / f64::from(FULL_SPEED) * tpf;
                at.0 + ((t - here) * v).round() as i64
            };
            let after = |i: usize| remap.keys.get(i).map(|k| k.at.0);
            let lo = key.checked_sub(1).and_then(after).map_or(c.source_in.0, |p| p + 1);
            let hi = after(key + 1).unwrap_or(c.source_out(rate).0) - 1;
            if lo > hi {
                return Err(EditError::Unchanged);
            }
            let remap = c.remap.as_mut().expect("checked");
            remap.keys[key].at = Tick(moved.clamp(lo, hi));
            Ok(())
        })
    }

    /// 클립의 시간 다시 매기기를 `f`로 바꾸고, 같은 원본 끝까지 보이게 길이를 맞춘다(다음 클립 앞까지만 늘어나고,
    /// 반올림으로 원본 끝을 넘으면 줄인다). 속도/지속 시간을 바꾼 클립, 그래픽, 소리 클립이면 거부한다.
    pub(crate) fn change_remap(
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
            Some(r) => r.last_time_of(new.source_in, end, rate),
            None => (end.0 - new.source_in.0) as f64 / tick_per_frame(rate),
        };
        new.frames = (frames.round() as i64).max(1);
        if let Some(next) = next {
            new.frames = new.frames.min(next - new.start.0);
        }
        let (_, length) = sources(old.asset).ok_or(EditError::UnknownAsset(old.asset))?;
        while new.frames > 1 && new.source_out(rate) > length {
            new.frames -= 1;
        }
        *self.track_mut(track).expect("found").clip_mut(clip).expect("found") = new;
        self.settle_transitions();
        Ok(())
    }
}
