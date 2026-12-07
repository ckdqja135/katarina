//! 클립의 고정 효과: 모션(위치·비율·회전), 불투명도, 볼륨(FilmCraft·프리미어의 효과 컨트롤 맨 위
//! 효과들, `crates/project/src/effect.rs`).
//!
//! 값은 0.1 단위의 정수로 둔다. 정확히 같은지 비교할 수 있어 렌더 계획이 같은 효과의 구간을 합치고,
//! 저장한 값이 그대로 돌아온다. 비율 100%는 지금처럼 화면에 맞춘 크기다(FilmCraft의 "프레임 크기로
//! 비율 조정"을 켠 것과 같다).
//!
//! **키프레임**: 속성마다 시계(애니메이션)를 켜면 원본 시각에 값을 찍고, 그 사이는 선형으로 바뀐다
//! (FilmCraft `crates/project/src/keyframe.rs`의 기본 보간). 첫 키프레임 앞은 첫 값, 마지막 뒤는 마지막
//! 값이다. 시각은 원본 시각이라 클립을 자르거나 옮겨도 키프레임은 영상 내용에 붙어 따라간다. 시계가
//! 켜진 속성의 값을 바꾸면 재생 헤드 자리(클립 안으로 맞춘다)의 키프레임을 만들거나 고친다.

use serde::{Deserialize, Serialize};

use crate::edit::EditError;
use crate::model::ClipId;
use crate::time::{FrameRate, SeqFrame, Tick};
use crate::timeline::{Clip, Sequence};

/// 클립 하나의 고정 효과. 영상 클립은 모션과 불투명도를, 소리 클립은 볼륨을 쓴다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Effects {
    /// 클립 가운데가 놓이는 화면 위치(시퀀스 픽셀, 0.1 단위). `None`이면 화면 가운데.
    pub position: Option<(i32, i32)>,
    /// 비율(0.1% 단위, 1000이 100%). 화면에 맞춘 크기에 곱한다.
    pub scale: i32,
    /// 회전(0.1° 단위, 시계 방향).
    pub rotation: i32,
    /// 불투명도(0.1% 단위, 0–1000).
    pub opacity: i32,
    /// 볼륨 레벨(0.1dB 단위).
    pub volume: i32,
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            position: None,
            scale: 1000,
            rotation: 0,
            opacity: 1000,
            volume: 0,
        }
    }
}

/// 값의 범위(0.1 단위). FilmCraft와 같다.
pub const SCALE_RANGE: (i32, i32) = (0, 100_000);
pub const ROTATION_RANGE: (i32, i32) = (-360_000, 360_000);
pub const OPACITY_RANGE: (i32, i32) = (0, 1000);
pub const VOLUME_RANGE: (i32, i32) = (-2875, 150);
pub const POSITION_RANGE: (i32, i32) = (-1_000_000, 1_000_000);

impl Effects {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// 모션과 불투명도가 기본값이라 영상이 화면에 맞춘 그대로 보이는지.
    pub fn is_plain_picture(&self) -> bool {
        Self { volume: 0, ..*self }.is_default()
    }

    /// 범위 밖의 값을 범위 안으로.
    pub fn clamped(self) -> Self {
        let clamp = |v: i32, (lo, hi): (i32, i32)| v.clamp(lo, hi);
        Self {
            position: self
                .position
                .map(|(x, y)| (clamp(x, POSITION_RANGE), clamp(y, POSITION_RANGE))),
            scale: clamp(self.scale, SCALE_RANGE),
            rotation: clamp(self.rotation, ROTATION_RANGE),
            opacity: clamp(self.opacity, OPACITY_RANGE),
            volume: clamp(self.volume, VOLUME_RANGE),
        }
    }

    /// `width × height` 시퀀스에서 클립 가운데의 위치(픽셀).
    pub fn center(&self, width: u32, height: u32) -> (f64, f64) {
        self.position
            .map_or((f64::from(width) / 2.0, f64::from(height) / 2.0), |(x, y)| {
                (f64::from(x) / 10.0, f64::from(y) / 10.0)
            })
    }
}

/// 효과 컨트롤에서 바꾼 것. 작업 내역의 이름이 된다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EffectEdit {
    Motion,
    Opacity,
    Volume,
    /// 효과 하나를 기본값으로 되돌린다.
    Reset,
}

impl EffectEdit {
    pub fn label(self) -> &'static str {
        match self {
            EffectEdit::Motion => "모션 변경",
            EffectEdit::Opacity => "불투명도 변경",
            EffectEdit::Volume => "볼륨 변경",
            EffectEdit::Reset => "효과 재설정",
        }
    }
}

/// 키프레임을 가질 수 있는 속성.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Property {
    Position,
    Scale,
    Rotation,
    Opacity,
    Volume,
}

impl Property {
    pub const ALL: [Property; 5] = [
        Property::Position,
        Property::Scale,
        Property::Rotation,
        Property::Opacity,
        Property::Volume,
    ];

    /// 효과 컨트롤의 이름.
    pub fn name(self) -> &'static str {
        match self {
            Property::Position => "위치",
            Property::Scale => "비율",
            Property::Rotation => "회전",
            Property::Opacity => "불투명도",
            Property::Volume => "레벨",
        }
    }

    /// 영상의 모양(모션)을 바꾸는 속성인지.
    pub fn moves(self) -> bool {
        matches!(self, Property::Position | Property::Scale | Property::Rotation)
    }

    /// 효과의 이 속성 값. 위치는 (x, y)이고 `None`(화면 가운데)이면 `center`, 나머지는 (값, 0)이다.
    pub fn read(self, e: &Effects, center: (i32, i32)) -> (i32, i32) {
        match self {
            Property::Position => e.position.unwrap_or(center),
            Property::Scale => (e.scale, 0),
            Property::Rotation => (e.rotation, 0),
            Property::Opacity => (e.opacity, 0),
            Property::Volume => (e.volume, 0),
        }
    }

    pub fn write(self, e: &mut Effects, v: (i32, i32)) {
        match self {
            Property::Position => e.position = Some(v),
            Property::Scale => e.scale = v.0,
            Property::Rotation => e.rotation = v.0,
            Property::Opacity => e.opacity = v.0,
            Property::Volume => e.volume = v.0,
        }
    }

    /// 두 효과에서 이 속성이 같은지(위치의 `None`은 그대로 비교한다).
    fn same(self, a: &Effects, b: &Effects) -> bool {
        match self {
            Property::Position => a.position == b.position,
            _ => self.read(a, (0, 0)) == self.read(b, (0, 0)),
        }
    }
}

/// 키프레임 하나: 원본 시각과 그때의 값(0.1 단위, 위치는 (x, y), 나머지는 (값, 0)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Keyframe {
    pub at: Tick,
    pub value: (i32, i32),
}

/// 클립의 키프레임: 속성마다 원본 시각 순서. 비어 있으면 그 속성은 시간에 따라 바뀌지 않는다(시계가
/// 꺼져 있다).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Keyframes {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub position: Vec<Keyframe>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scale: Vec<Keyframe>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rotation: Vec<Keyframe>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub opacity: Vec<Keyframe>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub volume: Vec<Keyframe>,
}

impl Keyframes {
    pub fn is_empty(&self) -> bool {
        Property::ALL.iter().all(|p| self.of(*p).is_empty())
    }

    pub fn of(&self, p: Property) -> &[Keyframe] {
        match p {
            Property::Position => &self.position,
            Property::Scale => &self.scale,
            Property::Rotation => &self.rotation,
            Property::Opacity => &self.opacity,
            Property::Volume => &self.volume,
        }
    }

    pub fn of_mut(&mut self, p: Property) -> &mut Vec<Keyframe> {
        match p {
            Property::Position => &mut self.position,
            Property::Scale => &mut self.scale,
            Property::Rotation => &mut self.rotation,
            Property::Opacity => &mut self.opacity,
            Property::Volume => &mut self.volume,
        }
    }

    /// 영상의 모양이나 불투명도가 시간에 따라 바뀌는지.
    pub fn changes_picture(&self) -> bool {
        Property::ALL
            .iter()
            .any(|p| *p != Property::Volume && !self.of(*p).is_empty())
    }

    /// 원본 시각 `at`의 값: 앞뒤 키프레임 사이를 선형으로. 키프레임이 없으면 `None`.
    pub fn value_at(&self, p: Property, at: Tick) -> Option<(f64, f64)> {
        let keys = self.of(p);
        let (first, last) = (keys.first()?, keys.last()?);
        let f = |k: &Keyframe| (f64::from(k.value.0), f64::from(k.value.1));
        if at <= first.at {
            return Some(f(first));
        }
        if at >= last.at {
            return Some(f(last));
        }
        let next = keys.iter().position(|k| k.at > at)?;
        let (a, b) = (&keys[next - 1], &keys[next]);
        let p = (at.0 - a.at.0) as f64 / (b.at.0 - a.at.0) as f64;
        let ((ax, ay), (bx, by)) = (f(a), f(b));
        Some((ax + (bx - ax) * p, ay + (by - ay) * p))
    }

    /// `at`의 키프레임을 `value`로 만들거나 고친다(시각 순서를 지킨다).
    fn put(&mut self, p: Property, at: Tick, value: (i32, i32)) {
        let keys = self.of_mut(p);
        match keys.binary_search_by_key(&at, |k| k.at) {
            Ok(i) => keys[i].value = value,
            Err(i) => keys.insert(i, Keyframe { at, value }),
        }
    }
}

impl Clip {
    /// 재생 헤드 `at`(클립 안으로 맞춘다)의 원본 시각: 키프레임을 찍는 자리. `rate`는 시퀀스 프레임 레이트.
    pub fn key_time(&self, at: SeqFrame, rate: FrameRate) -> Tick {
        let last = SeqFrame((self.end().0 - 1).max(self.start.0));
        self.source_at(SeqFrame(at.0.clamp(self.start.0, last.0)), rate)
    }

    /// 원본 시각 `at`(키프레임의 자리)이 시퀀스에서 놓이는 프레임. `rate`는 시퀀스 프레임 레이트.
    pub fn key_frame(&self, at: Tick, rate: FrameRate) -> SeqFrame {
        SeqFrame(self.start.0 + rate.tick_to_frame(Tick(at.0 - self.source_in.0)))
    }

    /// 재생 헤드 `at`에서의 고정 효과(키프레임을 반영해 0.1 단위로 반올림한 값).
    pub fn effects_at(&self, at: SeqFrame, rate: FrameRate) -> Effects {
        let mut e = self.effects;
        if self.keyframes.is_empty() {
            return e;
        }
        let t = self.key_time(at, rate);
        for p in Property::ALL {
            if let Some((x, y)) = self.keyframes.value_at(p, t) {
                p.write(&mut e, (x.round() as i32, y.round() as i32));
            }
        }
        e
    }
}

impl Sequence {
    /// 시퀀스 크기의 가운데(0.1 단위): 위치가 `None`인 효과의 위치.
    fn center_tenths(&self) -> (i32, i32) {
        let output = self.output();
        ((output.width * 5) as i32, (output.height * 5) as i32)
    }

    fn effects_target(&mut self, clip: ClipId) -> Result<&mut Clip, EditError> {
        let track = self.clip(clip).ok_or(EditError::ClipNotFound(clip))?.0.id;
        self.unlocked(track)?;
        self.track_mut(track)
            .and_then(|t| t.clip_mut(clip))
            .ok_or(EditError::ClipNotFound(clip))
    }

    /// 클립의 고정 효과를 재생 헤드 `at`의 값으로 바꾼다. 범위 밖의 값은 범위 안으로 맞춘다. 시계가 켜진
    /// 속성은 `at`의 키프레임을 만들거나 고치고, 나머지는 그 값으로 둔다. 잠긴 트랙은 바꾸지 않는다.
    pub fn set_effects(&mut self, clip: ClipId, effects: Effects, at: SeqFrame) -> Result<(), EditError> {
        let (rate, center) = (self.frame_rate(), self.center_tenths());
        let effects = effects.clamped();
        let target = self.effects_target(clip)?;
        let now = target.effects_at(at, rate);
        let tick = target.key_time(at, rate);
        let mut changed = false;
        for p in Property::ALL {
            if !target.keyframes.of(p).is_empty() {
                if p.read(&effects, center) != p.read(&now, center) {
                    target.keyframes.put(p, tick, p.read(&effects, center));
                    changed = true;
                }
            } else if !p.same(&effects, &target.effects) {
                if p == Property::Position {
                    target.effects.position = effects.position;
                } else {
                    p.write(&mut target.effects, p.read(&effects, center));
                }
                changed = true;
            }
        }
        if changed { Ok(()) } else { Err(EditError::Unchanged) }
    }

    /// 속성의 시계를 켜거나 끈다. 켜면 재생 헤드 자리에 지금 값으로 첫 키프레임을 찍고, 끄면 재생 헤드
    /// 자리의 값을 남기고 키프레임을 모두 지운다(FilmCraft와 같다).
    pub fn toggle_animation(&mut self, clip: ClipId, p: Property, at: SeqFrame) -> Result<(), EditError> {
        let (rate, center) = (self.frame_rate(), self.center_tenths());
        let target = self.effects_target(clip)?;
        let now = p.read(&target.effects_at(at, rate), center);
        let tick = target.key_time(at, rate);
        if target.keyframes.of(p).is_empty() {
            target.keyframes.put(p, tick, now);
        } else {
            p.write(&mut target.effects, now);
            target.keyframes.of_mut(p).clear();
        }
        Ok(())
    }

    /// 재생 헤드 자리에 키프레임이 있으면 지우고, 없으면 지금 값으로 찍는다. 시계가 켜진 속성만 된다.
    /// 마지막 키프레임을 지우면 그 값이 남고 시계가 꺼진다.
    pub fn toggle_keyframe(&mut self, clip: ClipId, p: Property, at: SeqFrame) -> Result<(), EditError> {
        let (rate, center) = (self.frame_rate(), self.center_tenths());
        let target = self.effects_target(clip)?;
        if target.keyframes.of(p).is_empty() {
            return Err(EditError::NotAnimated);
        }
        let now = p.read(&target.effects_at(at, rate), center);
        let tick = target.key_time(at, rate);
        let keys = target.keyframes.of_mut(p);
        match keys.iter().position(|k| k.at == tick) {
            Some(i) => {
                keys.remove(i);
                if keys.is_empty() {
                    p.write(&mut target.effects, now);
                }
            }
            None => target.keyframes.put(p, tick, now),
        }
        Ok(())
    }
}

/// 프레임 크기의 범위(짝수만).
pub const FRAME_SIZE_RANGE: (u32, u32) = (16, 8192);

impl Sequence {
    /// 프레임 크기를 바꾼다. `scale_motion`이면 옛 화면 전체가 새 화면 안에 들어가는 배율로 위치(키프레임
    /// 포함)를 화면 가운데 기준으로 옮겨, 화면 비율이 바뀌어도 구성이 그대로 가운데에 놓인다(FilmCraft
    /// `crates/edit/src/frame_size.rs`). 비율은 화면에 맞춘 크기에 대한 값이라 그대로 둔다. 위치가
    /// `None`(화면 가운데)인 클립은 새 가운데를 따른다.
    pub(crate) fn set_frame_size(&mut self, width: u32, height: u32, scale_motion: bool) -> Result<(), EditError> {
        let (lo, hi) = FRAME_SIZE_RANGE;
        if !(lo..=hi).contains(&width) || !(lo..=hi).contains(&height) || width % 2 == 1 || height % 2 == 1 {
            return Err(EditError::BadFrameSize);
        }
        let old = self.output();
        if scale_motion {
            let (w0, h0, w1, h1) = (
                f64::from(old.width),
                f64::from(old.height),
                f64::from(width),
                f64::from(height),
            );
            let k = (w1 / w0).min(h1 / h0);
            let map = |(x, y): (i32, i32)| {
                (
                    (w1 * 5.0 + k * (f64::from(x) - w0 * 5.0)).round() as i32,
                    (h1 * 5.0 + k * (f64::from(y) - h0 * 5.0)).round() as i32,
                )
            };
            for clip in self.video.iter_mut().flat_map(|t| t.clips.iter_mut()) {
                clip.effects.position = clip.effects.position.map(map);
                for key in &mut clip.keyframes.position {
                    key.value = map(key.value);
                }
            }
        }
        self.output.width = width;
        self.output.height = height;
        Ok(())
    }

    /// 시퀀스 설정을 바꾼다: 이름(비우면 그대로), 프레임 크기, 오디오 샘플 레이트(8–192kHz). 바뀐 것이
    /// 없으면 [`EditError::Unchanged`].
    pub fn set_settings(
        &mut self,
        name: &str,
        size: (u32, u32),
        sample_rate: u32,
        scale_motion: bool,
    ) -> Result<(), EditError> {
        if !(8_000..=192_000).contains(&sample_rate) {
            return Err(EditError::BadSampleRate);
        }
        let name = name.trim();
        let old = (self.name.clone(), self.output(), self.sample_rate());
        if (old.1.width, old.1.height) != size {
            self.set_frame_size(size.0, size.1, scale_motion)?;
        }
        if !name.is_empty() {
            self.name = name.to_string();
        }
        self.sample_rate = sample_rate;
        if (self.name.clone(), self.output(), self.sample_rate()) == old {
            return Err(EditError::Unchanged);
        }
        Ok(())
    }
}

/// `source`(보이는 크기) 원본이 `frame`을 남는 곳 없이 채우는 비율(0.1% 단위, 화면에 맞춘 크기에 대해).
pub fn fill_scale(source: (u32, u32), frame: (u32, u32)) -> i32 {
    let (iw, ih) = (f64::from(source.0.max(1)), f64::from(source.1.max(1)));
    let (w, h) = (f64::from(frame.0), f64::from(frame.1));
    let ratio = (w / iw).max(h / ih) / (w / iw).min(h / ih);
    // 남는 줄이 생기지 않게 올린다.
    (ratio * 1000.0 - 1e-6).ceil() as i32
}
