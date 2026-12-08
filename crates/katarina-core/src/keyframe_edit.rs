//! 키프레임 편집(FilmCraft `crates/engine/src/keyframe_move.rs`, `commands.rs`의 키프레임 명령): 지우기, 시간
//! 옮기기, 보간 바꾸기, 값·영향 고치기. 클립의 고정 효과(모션·불투명도·볼륨), 클립 효과의 매개변수, 그래픽
//! 레이어의 키프레임을 같은 방법으로 다룬다. 불투명도 마스크의 값(마스크 패스·페더·불투명도·확장)도 같다.
//!
//! - **지우기**: 마지막 키프레임을 지우면 그 값이 고정 값으로 남고 시계가 꺼진다.
//! - **옮기기**: 고른 키프레임들을 시퀀스 프레임 수만큼 함께 옮긴다(속도·거꾸로 재생을 따라 원본 시각으로).
//!   하나라도 클립 밖으로 나가면 아무것도 옮기지 않는다. 옮긴 자리에 있던 키프레임은 덮인다.

use std::collections::BTreeMap;

use crate::edit::EditError;
use crate::effects::{Keyframe, Property};
use crate::graphic_design::{Key, Param};
use crate::keyframe::Interp;
use crate::mask::{MaskParam, MaskPath, PathKey};
use crate::model::ClipId;
use crate::time::Tick;
use crate::timeline::Sequence;

/// 키프레임이 있는 줄: 클립의 고정 효과 하나, 클립 효과(`index`번째)의 매개변수 하나, 그래픽 레이어(uid)의
/// 매개변수 하나, 또는 불투명도 마스크(uid)의 값 하나.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum KeyTarget {
    Intrinsic(Property),
    Fx { index: usize, param: usize },
    Graphic { layer: u64, param: Param },
    Mask { mask: u64, param: MaskParam },
}

/// 키프레임 하나: 클립, 줄, 원본 시각.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyRef {
    pub clip: ClipId,
    pub target: KeyTarget,
    pub at: Tick,
}

/// 키프레임 값·영향 고치기(없는 것은 그대로).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyChange {
    /// 0.1 단위(위치는 (x, y), 나머지는 (값, 0)). 그래픽의 색·글은 여기서 바꾸지 않는다.
    pub value: Option<(i32, i32)>,
    pub out_influence: Option<i32>,
    pub in_influence: Option<i32>,
    /// 키프레임을 이 원본 시각으로 옮긴다(그 자리에 있던 키프레임은 덮인다).
    pub at: Option<Tick>,
}

/// 클립의 원본 시각 `at`을 시퀀스 프레임 `delta`만큼 옮긴 시각(키프레임 옮기기와 같은 식: 속도만큼, 거꾸로
/// 재생이면 반대로).
pub fn moved_key_time(clip: &crate::timeline::Clip, rate: crate::time::FrameRate, at: Tick, delta: i64) -> Tick {
    let ticks = clip.pace.scale(rate.frame_to_tick(delta.abs())).0 * delta.signum();
    Tick(at.0 + if clip.pace.reverse { -ticks } else { ticks })
}

/// 두 종류 키프레임을 같은 방법으로 다룬다.
trait LaneKey {
    fn time(&self) -> i64;
    fn set_time(&mut self, t: i64);
    fn interp_mut(&mut self) -> &mut Interp;
    fn influences_mut(&mut self) -> (&mut i32, &mut i32);
}

impl LaneKey for Keyframe {
    fn time(&self) -> i64 {
        self.at.0
    }
    fn set_time(&mut self, t: i64) {
        self.at = Tick(t);
    }
    fn interp_mut(&mut self) -> &mut Interp {
        &mut self.interp
    }
    fn influences_mut(&mut self) -> (&mut i32, &mut i32) {
        (&mut self.out_influence, &mut self.in_influence)
    }
}

impl LaneKey for PathKey {
    fn time(&self) -> i64 {
        self.at.0
    }
    fn set_time(&mut self, t: i64) {
        self.at = Tick(t);
    }
    fn interp_mut(&mut self) -> &mut Interp {
        &mut self.interp
    }
    fn influences_mut(&mut self) -> (&mut i32, &mut i32) {
        (&mut self.out_influence, &mut self.in_influence)
    }
}

impl LaneKey for Key {
    fn time(&self) -> i64 {
        self.at
    }
    fn set_time(&mut self, t: i64) {
        self.at = t;
    }
    fn interp_mut(&mut self) -> &mut Interp {
        &mut self.interp
    }
    fn influences_mut(&mut self) -> (&mut i32, &mut i32) {
        (&mut self.out_influence, &mut self.in_influence)
    }
}

fn position<K: LaneKey>(keys: &[K], at: i64) -> Result<usize, EditError> {
    keys.iter().position(|k| k.time() == at).ok_or(EditError::NoKeyframe)
}

/// 줄의 키프레임들을 `delta`(원본 틱)만큼: 원래 것을 빼고, 옮긴 자리에 있던 것을 지우고, 넣고 정렬한다.
fn shift<K: LaneKey + Clone>(keys: &mut Vec<K>, times: &[i64], delta: i64) -> Result<(), EditError> {
    let mut moved = Vec::new();
    for &t in times {
        let i = position(keys, t)?;
        let mut k = keys.remove(i);
        k.set_time(t + delta);
        moved.push(k);
    }
    keys.retain(|k| moved.iter().all(|m| m.time() != k.time()));
    keys.extend(moved);
    keys.sort_by_key(LaneKey::time);
    Ok(())
}

/// 한 줄의 키프레임들(수 값은 고정 효과와 마스크의 페더·불투명도·확장, 경로는 마스크 패스).
enum Lane<'a> {
    Intrinsic(&'a mut Vec<Keyframe>),
    Graphic(&'a mut Vec<Key>),
    Path(&'a mut Vec<PathKey>),
}

impl Lane<'_> {
    fn index(&self, at: i64) -> Result<usize, EditError> {
        match self {
            Lane::Intrinsic(keys) => position(keys, at),
            Lane::Graphic(keys) => position(keys, at),
            Lane::Path(keys) => position(keys, at),
        }
    }

    fn key(&mut self, i: usize) -> &mut dyn LaneKeyDyn {
        match self {
            Lane::Intrinsic(keys) => &mut keys[i],
            Lane::Graphic(keys) => &mut keys[i],
            Lane::Path(keys) => &mut keys[i],
        }
    }

    fn shift(self, times: &[i64], delta: i64) -> Result<(), EditError> {
        match self {
            Lane::Intrinsic(keys) => shift(keys, times, delta),
            Lane::Graphic(keys) => shift(keys, times, delta),
            Lane::Path(keys) => shift(keys, times, delta),
        }
    }
}

/// 마지막 키프레임을 지웠을 때 고정 값으로 남는 것.
enum Last {
    Number((i32, i32)),
    Graphic(crate::graphic_design::Value),
    Path(MaskPath),
}

impl Sequence {
    /// 줄의 키프레임들에 `f`를 한다(잠긴 트랙은 거부). 그래픽 줄이 비면 그 매개변수의 키프레임을 뺀다.
    fn with_lane<R>(
        &mut self,
        clip: ClipId,
        target: KeyTarget,
        f: impl FnOnce(Lane<'_>) -> Result<R, EditError>,
    ) -> Result<R, EditError> {
        match target {
            KeyTarget::Intrinsic(p) => {
                let c = self.fx_target(clip)?;
                f(Lane::Intrinsic(c.keyframes.of_mut(p)))
            }
            // 효과 매개변수의 키프레임은 고정 효과와 같은 모양이다(값은 (값, 0)).
            KeyTarget::Fx { index, param } => {
                let fx = self.fx_mut(clip, index)?;
                let out = f(Lane::Intrinsic(fx.keys.entry(param).or_default()));
                if fx.keys.get(&param).is_some_and(Vec::is_empty) {
                    fx.keys.remove(&param);
                }
                out
            }
            KeyTarget::Graphic { layer, param } => {
                let g = self.graphic_target(clip)?;
                let l = g
                    .layers
                    .iter_mut()
                    .find(|l| l.uid == layer)
                    .ok_or(EditError::NoGraphic)?;
                let out = f(Lane::Graphic(l.keys.entry(param).or_default()));
                if l.keys.get(&param).is_some_and(Vec::is_empty) {
                    l.keys.remove(&param);
                }
                out
            }
            KeyTarget::Mask { mask, param } => {
                let c = self.fx_target(clip)?;
                let m = c.masks.iter_mut().find(|m| m.uid == mask).ok_or(EditError::NoMask)?;
                f(match param {
                    MaskParam::Path => Lane::Path(&mut m.path_keys),
                    MaskParam::Feather => Lane::Intrinsic(&mut m.feather_keys),
                    MaskParam::Opacity => Lane::Intrinsic(&mut m.opacity_keys),
                    MaskParam::Expansion => Lane::Intrinsic(&mut m.expansion_keys),
                })
            }
        }
    }

    /// 키프레임 하나를 지운다. 마지막이면 그 값이 고정 값으로 남는다.
    pub fn delete_keyframe(&mut self, key: KeyRef) -> Result<(), EditError> {
        let at = key.at.0;
        let removed = self.with_lane(key.clip, key.target, |lane| {
            let i = lane.index(at)?;
            Ok(match lane {
                Lane::Intrinsic(keys) => {
                    let k = keys.remove(i);
                    keys.is_empty().then_some(Last::Number(k.value))
                }
                Lane::Graphic(keys) => {
                    let k = keys.remove(i);
                    keys.is_empty().then_some(Last::Graphic(k.value))
                }
                Lane::Path(keys) => {
                    let k = keys.remove(i);
                    keys.is_empty().then_some(Last::Path(k.value))
                }
            })
        })?;
        match (key.target, removed) {
            (KeyTarget::Intrinsic(p), Some(Last::Number(v))) => p.write(&mut self.fx_target(key.clip)?.effects, v),
            (KeyTarget::Fx { index, param }, Some(Last::Number(v))) => {
                let fx = self.fx_mut(key.clip, index)?;
                fx.values = (0..fx.kind.params().len()).map(|i| fx.value(i)).collect();
                if let Some(slot) = fx.values.get_mut(param) {
                    *slot = fx.kind.params()[param].clamp(v.0);
                }
            }
            (KeyTarget::Mask { mask, param }, Some(last)) => {
                if let Some(m) = self.fx_target(key.clip)?.masks.iter_mut().find(|m| m.uid == mask) {
                    match (param, last) {
                        (MaskParam::Path, Last::Path(path)) => m.path = path,
                        (MaskParam::Feather, Last::Number(v)) => m.feather = v.0,
                        (MaskParam::Opacity, Last::Number(v)) => m.opacity = v.0,
                        (MaskParam::Expansion, Last::Number(v)) => m.expansion = v.0,
                        _ => {}
                    }
                }
            }
            (KeyTarget::Graphic { layer, param }, Some(Last::Graphic(v))) => {
                if let Some(l) = self
                    .graphic_target(key.clip)?
                    .layers
                    .iter_mut()
                    .find(|l| l.uid == layer)
                {
                    l.put(param, &v);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// 키프레임들의 보간을 바꾼다.
    pub fn set_interpolation(&mut self, keys: &[KeyRef], interp: Interp) -> Result<(), EditError> {
        if keys.is_empty() {
            return Err(EditError::NoKeyframe);
        }
        let mut changed = false;
        for key in keys {
            let at = key.at.0;
            changed |= self.with_lane(key.clip, key.target, |mut lane| {
                let i = lane.index(at)?;
                let slot = lane.key(i).interp();
                let before = *slot;
                *slot = interp;
                Ok(before != interp)
            })?;
        }
        if changed { Ok(()) } else { Err(EditError::Unchanged) }
    }

    /// 키프레임의 값이나 영향(1/1000, 0.01–1로 맞춘다)을 고친다.
    pub fn set_keyframe(&mut self, key: KeyRef, change: KeyChange) -> Result<(), EditError> {
        let at = key.at.0;
        let clamp = |v: i32| v.clamp(10, 1000);
        let changed = self.with_lane(key.clip, key.target, |mut lane| {
            let i = lane.index(at)?;
            let mut changed = false;
            {
                let (o, n) = lane.key(i).influences();
                if let Some(v) = change.out_influence.map(clamp) {
                    changed |= *o != v;
                    *o = v;
                }
                if let Some(v) = change.in_influence.map(clamp) {
                    changed |= *n != v;
                    *n = v;
                }
            }
            if let Some((x, y)) = change.value {
                match &mut lane {
                    Lane::Intrinsic(keys) => {
                        changed |= keys[i].value != (x, y);
                        keys[i].value = (x, y);
                    }
                    Lane::Graphic(keys) => {
                        use crate::graphic_design::Value;
                        let v = match keys[i].value {
                            Value::Num(_) => Value::Num(x),
                            Value::Point(..) => Value::Point(x, y),
                            _ => return Err(EditError::Unchanged),
                        };
                        changed |= keys[i].value != v;
                        keys[i].value = v;
                    }
                    // 마스크 패스는 수가 아니다(모니터에서 고친다).
                    Lane::Path(_) => return Err(EditError::Unchanged),
                }
            }
            if let Some(to) = change.at.filter(|t| t.0 != at) {
                lane.shift(&[at], to.0 - at)?;
                changed = true;
            }
            Ok(changed)
        })?;
        if changed { Ok(()) } else { Err(EditError::Unchanged) }
    }

    /// 고른 키프레임들을 시퀀스 프레임 `delta`만큼 함께 옮긴다. 원본 시각으로는 클립의 속도만큼(거꾸로 재생이면
    /// 반대로). 옮긴 키프레임이 하나라도 클립에 보이는 원본 구간 밖이면 거부한다.
    pub fn move_keyframes(&mut self, keys: &[KeyRef], delta: i64) -> Result<(), EditError> {
        if keys.is_empty() || keys.len() > 4096 {
            return Err(EditError::NoKeyframe);
        }
        if delta == 0 {
            return Err(EditError::Unchanged);
        }
        let rate = self.frame_rate();
        // 줄마다 (클립, 줄) → 원래 시각들.
        let mut lanes: BTreeMap<(ClipId, KeyTarget), Vec<i64>> = BTreeMap::new();
        for k in keys {
            lanes.entry((k.clip, k.target)).or_default().push(k.at.0);
        }
        for ((clip, target), times) in lanes {
            let (_, c) = self.clip(clip).ok_or(EditError::ClipNotFound(clip))?;
            if c.pace.hold.is_some() {
                return Err(EditError::KeyframeOutsideClip);
            }
            let media = moved_key_time(c, rate, Tick(0), delta).0;
            let (lo, hi) = (c.source_in.0, c.source_out(rate).0 - 1);
            if times.iter().any(|t| !(lo..=hi).contains(&(t + media))) {
                return Err(EditError::KeyframeOutsideClip);
            }
            self.with_lane(clip, target, |lane| lane.shift(&times, media))?;
        }
        Ok(())
    }
}

/// 보간과 영향을 다루는 쪽(닫힌 곳에서 두 종류를 함께 받는다).
trait LaneKeyDyn {
    fn interp(&mut self) -> &mut Interp;
    fn influences(&mut self) -> (&mut i32, &mut i32);
}

impl<K: LaneKey> LaneKeyDyn for K {
    fn interp(&mut self) -> &mut Interp {
        self.interp_mut()
    }
    fn influences(&mut self) -> (&mut i32, &mut i32) {
        self.influences_mut()
    }
}
