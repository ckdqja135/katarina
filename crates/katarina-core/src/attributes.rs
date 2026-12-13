//! 편집 ▸ 특성 붙여넣기…·특성 제거…: 복사한 클립의 모션·불투명도·시간 다시 매기기·볼륨·채널 볼륨·패너·효과를
//! 고른 클립에 붙여 넣거나 고른 클립에서 기본값으로 되돌린다.
//!
//! FilmCraft(`crates/engine/src/clip_ops/edit_menu.rs`의 `paste_attributes`·`remove_attributes`, MIT/Apache-2.0)와
//! 같다: 연결 클립도 함께 다루고, 영상 클립은 복사한 첫 영상 클립에서, 소리 클립은 첫 소리 클립에서 붙여 넣는다.
//! 효과는 고른 종류만 덧붙이거나 지우고(기본 사운드 패널이 관리하는 효과는 빼고), 키프레임은 "특성 시간 비율 조정"이 켜져 있으면 원본
//! 구간의 비율로, 꺼져 있으면 클립 시작에서 같은 거리에 놓는다.

use serde::{Deserialize, Serialize};

use crate::edit::{EditError, SourceLength};
use crate::effects::{Effects, Keyframe, Keyframes, Property};
use crate::fx::{Fx, FxKind};
use crate::mask::Mask;
use crate::model::ClipId;
use crate::time::{FrameRate, Tick};
use crate::timeline::{Clip, Sequence, TrackKind};

/// 붙여 넣거나 지울 특성(대화 상자의 확인란).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attributes {
    pub motion: bool,
    pub opacity: bool,
    pub time_remap: bool,
    pub volume: bool,
    pub channel_volume: bool,
    pub panner: bool,
    /// 붙여 넣거나 지울 효과의 종류.
    pub effects: Vec<FxKind>,
}

/// 특성 붙여넣기·제거가 다루는 효과인지: 기본 사운드 패널이 관리하는 효과는 빠진다.
pub fn is_attribute_effect(fx: &Fx) -> bool {
    !fx.essential
}

const MOTION: [Property; 6] = [
    Property::Position,
    Property::Scale,
    Property::Rotation,
    Property::ScaleWidth,
    Property::Anchor,
    Property::AntiFlicker,
];

/// `from`의 원본 시각을 `to`의 원본 시각으로 옮긴다.
fn retime(from: &Clip, to: &Clip, scale: bool, rate: FrameRate) -> impl Fn(Tick) -> Tick + use<> {
    let (f0, f1) = (from.source_in, from.source_out(rate));
    let (t0, t1) = (to.source_in, to.source_out(rate));
    move |k: Tick| {
        if scale && f1 > f0 {
            let r = (k.0 - f0.0) as f64 / (f1.0 - f0.0) as f64;
            Tick(t0.0 + (r * (t1.0 - t0.0) as f64).round() as i64)
        } else {
            Tick(t0.0 + (k.0 - f0.0))
        }
    }
}

pub(crate) fn moved(keys: &[Keyframe], map: &impl Fn(Tick) -> Tick) -> Vec<Keyframe> {
    keys.iter().map(|k| Keyframe { at: map(k.at), ..*k }).collect()
}

/// 고정 효과의 값을 가져올 곳: 클립이나 효과 사전 설정.
pub(crate) struct Source<'a> {
    pub effects: &'a Effects,
    pub keyframes: &'a Keyframes,
    pub masks: &'a [Mask],
}

impl<'a> From<&'a Clip> for Source<'a> {
    fn from(clip: &'a Clip) -> Self {
        Self {
            effects: &clip.effects,
            keyframes: &clip.keyframes,
            masks: &clip.masks,
        }
    }
}

/// 마스크들의 키프레임 시각을 `map`으로 옮긴 것.
pub(crate) fn moved_masks(masks: &[Mask], map: &impl Fn(Tick) -> Tick) -> Vec<Mask> {
    masks
        .iter()
        .map(|m| {
            let mut m = m.clone();
            for k in &mut m.path_keys {
                k.at = map(k.at);
            }
            for keys in [&mut m.feather_keys, &mut m.opacity_keys, &mut m.expansion_keys] {
                *keys = moved(keys, map);
            }
            m
        })
        .collect()
}

/// `what`의 고정 효과 값들을 `e`에서 `dst`로 옮기고, 그 효과들의 키프레임 속성을 돌려준다.
pub(crate) fn copy_fixed(dst: &mut Effects, e: &Effects, what: &Attributes) -> Vec<Property> {
    let mut props: Vec<Property> = Vec::new();
    if what.motion {
        dst.position = e.position;
        dst.scale = e.scale;
        dst.rotation = e.rotation;
        dst.anchor = e.anchor;
        dst.scale_width = e.scale_width;
        dst.uniform_scale = e.uniform_scale;
        dst.anti_flicker = e.anti_flicker;
        props.extend(MOTION);
    }
    if what.opacity {
        dst.opacity = e.opacity;
        dst.blend = e.blend;
        props.push(Property::Opacity);
    }
    if what.volume {
        dst.volume = e.volume;
        dst.volume_bypass = e.volume_bypass;
        props.push(Property::Volume);
    }
    if what.channel_volume {
        dst.channel = e.channel;
        dst.channel_bypass = e.channel_bypass;
        props.extend([Property::ChannelLeft, Property::ChannelRight]);
    }
    if what.panner {
        dst.balance = e.balance;
        props.push(Property::Balance);
    }
    props
}

/// 고정 효과(모션·불투명도·볼륨·채널 볼륨·패너)의 특성들을 `src`(없으면 기본값)로 맞춘다.
pub(crate) fn set_fixed(dst: &mut Clip, src: Option<(Source<'_>, &dyn Fn(Tick) -> Tick)>, what: &Attributes) {
    let fresh = Effects::default();
    let e = src.as_ref().map_or(&fresh, |(s, _)| s.effects);
    let props = copy_fixed(&mut dst.effects, e, what);
    if what.opacity {
        dst.masks = match &src {
            Some((s, map)) => moved_masks(s.masks, map),
            None => Vec::new(),
        };
    }
    for p in props {
        *dst.keyframes.of_mut(p) = match &src {
            Some((s, map)) => moved(s.keyframes.of(p), map),
            None => Vec::new(),
        };
    }
}

impl Sequence {
    /// 편집 ▸ 특성 붙여넣기…: 고른 클립(연결 클립 포함)에 `video`·`audio`의 특성을 붙여 넣는다.
    pub fn paste_attributes(
        &mut self,
        clips: &[ClipId],
        video: Option<&Clip>,
        audio: Option<&Clip>,
        what: &Attributes,
        scale: bool,
        sources: SourceLength<'_>,
    ) -> Result<(), EditError> {
        self.change_attributes(clips, sources, |kind, dst, rate| {
            let src = if kind == TrackKind::Video { video } else { audio }?;
            let map = retime(src, dst, scale, rate);
            set_fixed(dst, Some((src.into(), &map)), what);
            let wanted = |f: &&Fx| is_attribute_effect(f) && what.effects.contains(&f.kind);
            dst.fx.extend(src.fx.iter().filter(wanted).map(|f| {
                let mut f = f.clone();
                for keys in f.keys.values_mut() {
                    *keys = moved(keys, &map);
                }
                f
            }));
            what.time_remap.then(|| {
                src.remap.clone().map(|mut r| {
                    for k in &mut r.keys {
                        k.at = map(k.at);
                    }
                    r
                })
            })
        })
    }

    /// 편집 ▸ 특성 제거…: 고른 클립(연결 클립 포함)의 특성을 기본값으로 되돌리고 고른 종류의 효과를 지운다(기본
    /// 사운드 패널이 관리하는 효과는 남긴다).
    pub fn remove_attributes(
        &mut self,
        clips: &[ClipId],
        what: &Attributes,
        sources: SourceLength<'_>,
    ) -> Result<(), EditError> {
        self.change_attributes(clips, sources, |_, dst, _| {
            set_fixed(dst, None, what);
            dst.fx
                .retain(|f| !is_attribute_effect(f) || !what.effects.contains(&f.kind));
            what.time_remap.then_some(None)
        })
    }

    /// 고른 클립과 연결 클립을 `edit`로 고친다. `edit`가 돌려준 시간 다시 매기기(`Some`)는 다시 매길 수 있는 클립에만
    /// 넣는다(클립 길이도 맞춘다). 바뀐 클립이 없으면 [`EditError::Unchanged`].
    fn change_attributes(
        &mut self,
        clips: &[ClipId],
        sources: SourceLength<'_>,
        edit: impl Fn(TrackKind, &mut Clip, FrameRate) -> Option<Option<crate::remap::Remap>>,
    ) -> Result<(), EditError> {
        let targets = self.with_links(clips)?;
        if targets.is_empty() {
            return Err(EditError::NothingSelected);
        }
        let rate = self.frame_rate();
        self.transaction(|seq| {
            let mut changed = false;
            for id in targets {
                let track = seq.track_of(id)?;
                seq.unlocked(track)?;
                let kind = seq.track(track).expect("found").kind;
                let clip = seq.track_mut(track).expect("found").clip_mut(id).expect("found");
                let before = clip.clone();
                let remap = edit(kind, clip, rate);
                changed |= *clip != before;
                if let Some(remap) = remap {
                    match seq.change_remap(id, sources, |c, _| {
                        c.remap = remap;
                        Ok(())
                    }) {
                        Ok(()) => changed = true,
                        Err(EditError::Unchanged | EditError::NotRemappable) => {}
                        Err(e) => return Err(e),
                    }
                }
            }
            if changed { Ok(()) } else { Err(EditError::Unchanged) }
        })
    }
}
