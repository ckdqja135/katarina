//! 편집 ▸ 특성 붙여넣기…·특성 제거…: 복사한 클립의 모션·불투명도·시간 다시 매기기·볼륨·채널 볼륨·패너·효과를
//! 고른 클립에 붙여 넣거나 고른 클립에서 기본값으로 되돌린다.
//!
//! FilmCraft(`crates/engine/src/clip_ops/edit_menu.rs`의 `paste_attributes`·`remove_attributes`, MIT/Apache-2.0)와
//! 같다: 연결 클립도 함께 다루고, 영상 클립은 복사한 첫 영상 클립에서, 소리 클립은 첫 소리 클립에서 붙여 넣는다.
//! 효과는 고른 종류만 덧붙이거나 지우고(기본 사운드 패널이 관리하는 효과는 빼고), 키프레임은 "특성 시간 비율 조정"이 켜져 있으면 원본
//! 구간의 비율로, 꺼져 있으면 클립 시작에서 같은 거리에 놓는다.

use serde::{Deserialize, Serialize};

use crate::edit::{EditError, SourceLength};
use crate::effects::{Effects, Keyframe, Property};
use crate::fx::{Fx, FxKind};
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

fn moved(keys: &[Keyframe], map: &impl Fn(Tick) -> Tick) -> Vec<Keyframe> {
    keys.iter().map(|k| Keyframe { at: map(k.at), ..*k }).collect()
}

/// 고정 효과(모션·불투명도·볼륨·채널 볼륨·패너)의 특성들을 `src`(없으면 기본값)로 맞춘다.
fn set_fixed(dst: &mut Clip, src: Option<(&Clip, &dyn Fn(Tick) -> Tick)>, what: &Attributes) {
    let fresh = Effects::default();
    let e = src.map_or(&fresh, |(s, _)| &s.effects);
    let mut props: Vec<Property> = Vec::new();
    if what.motion {
        dst.effects.position = e.position;
        dst.effects.scale = e.scale;
        dst.effects.rotation = e.rotation;
        dst.effects.anchor = e.anchor;
        dst.effects.scale_width = e.scale_width;
        dst.effects.uniform_scale = e.uniform_scale;
        dst.effects.anti_flicker = e.anti_flicker;
        props.extend(MOTION);
    }
    if what.opacity {
        dst.effects.opacity = e.opacity;
        dst.effects.blend = e.blend;
        props.push(Property::Opacity);
        dst.masks = match src {
            Some((s, map)) => s
                .masks
                .iter()
                .map(|m| {
                    let mut m = m.clone();
                    for k in &mut m.path_keys {
                        k.at = map(k.at);
                    }
                    for keys in [&mut m.feather_keys, &mut m.opacity_keys, &mut m.expansion_keys] {
                        *keys = moved(keys, &map);
                    }
                    m
                })
                .collect(),
            None => Vec::new(),
        };
    }
    if what.volume {
        dst.effects.volume = e.volume;
        dst.effects.volume_bypass = e.volume_bypass;
        props.push(Property::Volume);
    }
    if what.channel_volume {
        dst.effects.channel = e.channel;
        dst.effects.channel_bypass = e.channel_bypass;
        props.extend([Property::ChannelLeft, Property::ChannelRight]);
    }
    if what.panner {
        dst.effects.balance = e.balance;
        props.push(Property::Balance);
    }
    for p in props {
        *dst.keyframes.of_mut(p) = match src {
            Some((s, map)) => moved(s.keyframes.of(p), &map),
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
            set_fixed(dst, Some((src, &map)), what);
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
