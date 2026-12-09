//! 키프레임 편집(FilmCraft `crates/engine/src/keyframe_move.rs`, `commands.rs`의 키프레임 명령): 지우기, 시간
//! 옮기기, 보간 바꾸기, 값·영향 고치기. 클립의 고정 효과(모션·불투명도·볼륨), 클립 효과의 매개변수, 그래픽
//! 레이어의 키프레임을 같은 방법으로 다룬다. 불투명도 마스크의 값(마스크 패스·페더·불투명도·확장)도 같다.
//!
//! - **지우기**: 마지막 키프레임을 지우면 그 값이 고정 값으로 남고 시계가 꺼진다.
//! - **옮기기**: 고른 키프레임들을 시퀀스 프레임 수만큼 함께 옮긴다(속도·거꾸로 재생을 따라 원본 시각으로).
//!   하나라도 클립 밖으로 나가면 아무것도 옮기지 않는다. 옮긴 자리에 있던 키프레임은 덮인다.
//! - **복사·붙여넣기**(프리미어와 같다): 고른 키프레임을 복사하고, 붙여 넣으면 가장 앞 키프레임이 재생 헤드에,
//!   나머지는 복사할 때의 간격(시퀀스 프레임)으로 놓인다. 같은 종류의 클립(영상·소리)의 같은 속성으로 가므로
//!   다른 클립에도 붙는다. 그 자리에 있던 키프레임은 덮인다.

use std::collections::BTreeMap;

use crate::edit::EditError;
use crate::effects::{Keyframe, Property};
use crate::fx::FxKind;
use crate::graphic_design::{Key, Param};
use crate::keyframe::Interp;
use crate::mask::{MaskParam, MaskPath, PathKey};
use crate::model::ClipId;
use crate::time::{SeqFrame, Tick};
use crate::timeline::{Sequence, TrackKind};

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
/// 재생이면 반대로, 시간 다시 매기기면 옮긴 프레임에 보이는 원본 시각).
pub fn moved_key_time(clip: &crate::timeline::Clip, rate: crate::time::FrameRate, at: Tick, delta: i64) -> Tick {
    if clip.remap.is_some() && clip.pace.hold.is_none() {
        return clip.source_at(SeqFrame(clip.key_frame(at, rate).0 + delta), rate);
    }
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

    /// 복사한 키프레임을 원본 시각 `times`에 넣는다(그 자리에 있던 것은 덮인다).
    fn put(self, copied: &Copied, times: &[i64]) -> Result<(), EditError> {
        match (self, copied) {
            (Lane::Intrinsic(keys), Copied::Number(from)) => put(keys, from, times),
            (Lane::Graphic(keys), Copied::Graphic(from)) => put(keys, from, times),
            (Lane::Path(keys), Copied::Path(from)) => put(keys, from, times),
            _ => return Err(EditError::NoKeyframeTarget),
        }
        Ok(())
    }
}

fn put<K: LaneKey + Clone>(keys: &mut Vec<K>, from: &[K], times: &[i64]) {
    keys.retain(|k| !times.contains(&k.time()));
    keys.extend(from.iter().zip(times).map(|(k, &t)| {
        let mut k = k.clone();
        k.set_time(t);
        k
    }));
    keys.sort_by_key(LaneKey::time);
    keys.dedup_by_key(|k| k.time());
}

/// 줄의 키프레임 가운데 원본 시각이 `times`에 있는 것.
fn picked<K: LaneKey + Clone>(keys: &[K], times: &[i64]) -> Vec<K> {
    keys.iter().filter(|k| times.contains(&k.time())).cloned().collect()
}

/// 복사한 키프레임(효과 컨트롤의 편집 ▸ 복사·잘라내기).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyClipboard {
    lanes: Vec<CopiedLane>,
}

impl KeyClipboard {
    pub fn is_empty(&self) -> bool {
        self.lanes.is_empty()
    }
}

/// 복사한 줄 하나.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CopiedLane {
    /// 복사한 클립의 트랙 종류: 같은 종류의 클립에 붙는다.
    kind: TrackKind,
    target: KeyTarget,
    /// 효과 매개변수의 줄이면 그 효과의 종류(붙일 클립에서 같은 종류의 효과를 찾는다).
    fx: Option<FxKind>,
    /// 키프레임마다 복사한 것 가운데 가장 앞 키프레임으로부터의 시퀀스 프레임 거리.
    frames: Vec<i64>,
    keys: Copied,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Copied {
    Number(Vec<Keyframe>),
    Graphic(Vec<Key>),
    Path(Vec<PathKey>),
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

    /// 키프레임들을 지운다(줄의 마지막이면 그 값이 고정 값으로 남는다).
    pub fn delete_keyframes(&mut self, keys: &[KeyRef]) -> Result<(), EditError> {
        if keys.is_empty() {
            return Err(EditError::NoKeyframe);
        }
        for key in keys {
            self.delete_keyframe(*key)?;
        }
        Ok(())
    }

    /// 키프레임들을 복사한다(없는 것은 건너뛴다).
    pub fn copy_keyframes(&self, keys: &[KeyRef]) -> KeyClipboard {
        let rate = self.frame_rate();
        let mut lanes: BTreeMap<(ClipId, KeyTarget), Vec<i64>> = BTreeMap::new();
        for k in keys {
            lanes.entry((k.clip, k.target)).or_default().push(k.at.0);
        }
        let mut copied = Vec::new();
        for ((clip, target), times) in lanes {
            let Some((track, c)) = self.clip(clip) else {
                continue;
            };
            let numbers =
                |keys: Option<&Vec<Keyframe>>| Copied::Number(picked(keys.map_or(&[][..], Vec::as_slice), &times));
            let (fx, keys) = match target {
                KeyTarget::Intrinsic(p) => (None, Copied::Number(picked(c.keyframes.of(p), &times))),
                KeyTarget::Fx { index, param } => {
                    let Some(fx) = c.fx.get(index) else {
                        continue;
                    };
                    (Some(fx.kind), numbers(fx.keys.get(&param)))
                }
                KeyTarget::Graphic { layer, param } => {
                    let Some(l) = c
                        .graphic
                        .as_ref()
                        .and_then(|g| g.layers.iter().find(|l| l.uid == layer))
                    else {
                        continue;
                    };
                    let keys = l.keys.get(&param).map_or(&[][..], Vec::as_slice);
                    (None, Copied::Graphic(picked(keys, &times)))
                }
                KeyTarget::Mask { mask, param } => {
                    let Some(m) = c.masks.iter().find(|m| m.uid == mask) else {
                        continue;
                    };
                    let keys = match param {
                        MaskParam::Path => Copied::Path(picked(&m.path_keys, &times)),
                        MaskParam::Feather => numbers(Some(&m.feather_keys)),
                        MaskParam::Opacity => numbers(Some(&m.opacity_keys)),
                        MaskParam::Expansion => numbers(Some(&m.expansion_keys)),
                    };
                    (None, keys)
                }
            };
            let at = |t: i64| c.key_frame(Tick(t), rate).0;
            let frames: Vec<i64> = match &keys {
                Copied::Number(k) => k.iter().map(|k| at(k.time())).collect(),
                Copied::Graphic(k) => k.iter().map(|k| at(k.time())).collect(),
                Copied::Path(k) => k.iter().map(|k| at(k.time())).collect(),
            };
            if !frames.is_empty() {
                copied.push(CopiedLane {
                    kind: track.kind,
                    target,
                    fx,
                    frames,
                    keys,
                });
            }
        }
        let first = copied.iter().flat_map(|l| l.frames.iter().copied()).min().unwrap_or(0);
        for lane in &mut copied {
            lane.frames.iter_mut().for_each(|f| *f -= first);
        }
        KeyClipboard { lanes: copied }
    }

    /// 복사한 키프레임을 `clips`(효과 컨트롤에 보이는 클립)에 붙여 넣는다: 가장 앞 키프레임이 재생 헤드 `at`(클립
    /// 안으로 맞춘다)에, 나머지는 복사할 때의 간격으로. 줄마다 같은 종류의 클립의 같은 속성으로 간다(효과는 같은
    /// 종류의 효과, 그래픽 레이어와 마스크는 같은 것). 프레임 고정 클립에는 붙지 않는다. 붙일 곳이 하나도 없으면
    /// 거부한다.
    pub fn paste_keyframes(&mut self, clips: &[ClipId], board: &KeyClipboard, at: SeqFrame) -> Result<(), EditError> {
        let rate = self.frame_rate();
        let mut pasted = false;
        for lane in &board.lanes {
            let Some((clip, c)) = clips.iter().find_map(|id| {
                self.clip(*id)
                    .filter(|(t, _)| t.kind == lane.kind)
                    .map(|(_, c)| (*id, c))
            }) else {
                continue;
            };
            if c.pace.hold.is_some() {
                continue;
            }
            let target = match lane.target {
                KeyTarget::Fx { index, param } => {
                    let same = |i: &usize| c.fx.get(*i).is_some_and(|f| Some(f.kind) == lane.fx);
                    let Some(index) = Some(index).filter(same).or_else(|| (0..c.fx.len()).find(same)) else {
                        continue;
                    };
                    KeyTarget::Fx { index, param }
                }
                KeyTarget::Graphic { layer, .. }
                    if !c
                        .graphic
                        .as_ref()
                        .is_some_and(|g| g.layers.iter().any(|l| l.uid == layer)) =>
                {
                    continue;
                }
                KeyTarget::Mask { mask, .. } if !c.masks.iter().any(|m| m.uid == mask) => continue,
                target => target,
            };
            let first = at.0.clamp(c.start.0, (c.end().0 - 1).max(c.start.0));
            let times: Vec<i64> = lane
                .frames
                .iter()
                .map(|f| c.source_at(SeqFrame(first + f), rate).0)
                .collect();
            self.with_lane(clip, target, |l| l.put(&lane.keys, &times))?;
            pasted = true;
        }
        if pasted {
            Ok(())
        } else {
            Err(EditError::NoKeyframeTarget)
        }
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
            let (lo, hi) = (c.source_in.0, c.source_out(rate).0 - 1);
            // 시간 다시 매기기면 키프레임마다 옮기는 원본 시간이 다르다: 앞으로 옮기면 뒤의 것부터 하나씩.
            if c.remap.is_some() {
                let mut moves: Vec<(i64, i64)> = times
                    .iter()
                    .map(|&t| (t, moved_key_time(c, rate, Tick(t), delta).0))
                    .collect();
                if moves.iter().any(|(_, to)| !(lo..=hi).contains(to)) {
                    return Err(EditError::KeyframeOutsideClip);
                }
                moves.sort_by_key(|(t, _)| if delta > 0 { -t } else { *t });
                for (t, to) in moves {
                    self.with_lane(clip, target, |lane| lane.shift(&[t], to - t))?;
                }
                continue;
            }
            let media = moved_key_time(c, rate, Tick(0), delta).0;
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
