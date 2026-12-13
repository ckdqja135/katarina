//! 효과 사전 설정(프리미어의 효과 패널 ▸ 사전 설정): 클립의 효과 몇 개를 값과 키프레임째 이름을 붙여 남기고
//! 다른 클립에 적용한다.
//!
//! - **담는 것**: 고정 효과(모션, 불투명도와 그 마스크, 볼륨, 채널 볼륨, 패너)와 적용한 효과. 기본 사운드 패널이
//!   관리하는 효과는 담지 않는다.
//! - **키프레임**: 시각은 저장한 클립의 시작 지점에서 잰 원본 시각이고, 그 클립의 원본 길이([`EffectPreset::length`])를
//!   같이 남긴다. 적용할 때 [`KeyframeMode`]대로 옮긴다: 비율 조정은 클립 길이에 맞춰 늘이고 줄이며, 시작 지점에
//!   고정은 시작에서의 거리를, 끝 지점에 고정은 끝에서의 거리를 지킨다.
//! - **위치**: 모션의 위치는 시퀀스 픽셀이라 저장한 시퀀스의 프레임 크기([`EffectPreset::frame`])에 대한 비율로
//!   옮긴다.
//! - **적용**: 고정 효과는 클립의 것을 바꾸고(마스크는 사전 설정에 있을 때만), 적용한 효과는 클립의 효과 목록 끝에
//!   더한다. 비디오 쪽(모션·불투명도·비디오 효과)은 영상 클립에, 오디오 쪽은 소리 클립에 들어가고, 연결된 클립도
//!   함께 받는다. 잠긴 트랙의 클립은 건너뛴다.
//! - **파일**: `{"format": "katarina.effect-presets", "version": 1, "presets": [...]}`. 프리미어에서 내보낸
//!   `.prfpset`은 [`prfpset`]가 읽는다.

pub mod prfpset;

use katarina_i18n::{t, tf, tn};
use serde::{Deserialize, Serialize};

use crate::attributes::{Attributes, Source, copy_fixed, moved, moved_masks, set_fixed};
use crate::edit::EditError;
use crate::effects::{Effects, Keyframe, Keyframes, Property};
use crate::fx::{Fx, FxKind};
use crate::mask::Mask;
use crate::model::ClipId;
use crate::render::RenderPlan;
use crate::time::{FrameRate, SeqFrame, TICKS_PER_SECOND, Tick};
use crate::timeline::{Clip, Sequence, TrackKind};

/// 사전 설정 파일 형식의 이름.
pub const FILE_FORMAT: &str = "katarina.effect-presets";
/// 사전 설정 파일 형식의 버전.
const VERSION: u32 = 1;
/// 이보다 큰 사전 설정 파일(우리 것이나 `.prfpset`)은 읽지 않는다.
pub const MAX_FILE_BYTES: u64 = 64 << 20;

/// 사전 설정의 키프레임을 적용할 클립에 놓는 방법(사전 설정 저장 대화 상자의 유형).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum KeyframeMode {
    /// 클립 길이에 맞춰 늘이고 줄인다.
    #[default]
    Scale,
    /// 클립 시작에서의 거리를 지킨다.
    AnchorIn,
    /// 클립 끝에서의 거리를 지킨다.
    AnchorOut,
}

impl KeyframeMode {
    pub const ALL: [KeyframeMode; 3] = [KeyframeMode::Scale, KeyframeMode::AnchorIn, KeyframeMode::AnchorOut];

    /// 대화 상자에 보이는 이름(한국어 원문, 보일 때 옮긴다).
    pub fn name(self) -> &'static str {
        match self {
            KeyframeMode::Scale => tn!("클립 길이에 맞춤"),
            KeyframeMode::AnchorIn => tn!("시작 지점에 고정"),
            KeyframeMode::AnchorOut => tn!("끝 지점에 고정"),
        }
    }

    /// 원본 길이가 `length`인 클립의 시작에서 잰 시각 `rel`을, 원본 구간이 `[t0, t1)`인 클립의 원본 시각으로 옮긴다.
    pub fn place(self, rel: Tick, length: Tick, (t0, t1): (Tick, Tick)) -> Tick {
        let at = match self {
            KeyframeMode::AnchorIn => i128::from(t0.0) + i128::from(rel.0),
            KeyframeMode::AnchorOut => i128::from(t1.0) - (i128::from(length.0) - i128::from(rel.0)),
            KeyframeMode::Scale if length.0 > 0 => {
                i128::from(t0.0) + i128::from(rel.0) * i128::from(t1.0 - t0.0) / i128::from(length.0)
            }
            KeyframeMode::Scale => i128::from(t0.0) + i128::from(rel.0),
        };
        Tick(at.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64)
    }
}

/// 사전 설정에 담은 고정 효과.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Fixed {
    pub motion: bool,
    pub opacity: bool,
    pub volume: bool,
    pub channel_volume: bool,
    pub panner: bool,
}

impl Fixed {
    /// `kind` 트랙의 클립이 받는 고정 효과(영상은 모션·불투명도, 소리는 볼륨·채널 볼륨·패너).
    fn attributes(self, kind: TrackKind) -> Attributes {
        let video = kind == TrackKind::Video;
        Attributes {
            motion: video && self.motion,
            opacity: video && self.opacity,
            volume: !video && self.volume,
            channel_volume: !video && self.channel_volume,
            panner: !video && self.panner,
            ..Attributes::default()
        }
    }
}

/// 효과 사전 설정.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectPreset {
    pub name: String,
    /// 효과 패널의 사전 설정 폴더 안의 폴더들(바깥부터). 가져온 프리미어 사전 설정의 빈이 그대로 온다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folder: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default)]
    pub mode: KeyframeMode,
    /// 저장한 클립의 원본 길이. 키프레임 시각은 그 클립의 시작 지점에서 잰다.
    pub length: Tick,
    /// 저장한 시퀀스의 프레임 크기(가로, 세로).
    pub frame: (u32, u32),
    #[serde(default)]
    pub fixed: Fixed,
    /// 고정 효과의 값([`EffectPreset::fixed`]가 고른 것만 쓴다).
    #[serde(default)]
    pub effects: Effects,
    /// 고정 효과의 키프레임(시각은 시작 지점에서 잰다).
    #[serde(default)]
    pub keyframes: Keyframes,
    /// 불투명도의 마스크(키프레임 시각은 시작 지점에서 잰다).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub masks: Vec<Mask>,
    /// 적용한 효과(키프레임 시각은 시작 지점에서 잰다).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fx: Vec<Fx>,
    /// 앱에 들어 있는 사전 설정(이름과 폴더는 한국어 원문이고 보일 때 옮긴다, 파일에 남기지 않는다).
    #[serde(skip)]
    pub builtin: bool,
}

impl EffectPreset {
    /// 비어 있는 사전 설정(1920×1080 시퀀스, 10초 클립에서 저장한 것처럼).
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            folder: Vec::new(),
            description: String::new(),
            mode: KeyframeMode::Scale,
            length: Tick(10 * TICKS_PER_SECOND as i64),
            frame: (1920, 1080),
            fixed: Fixed::default(),
            effects: Effects::default(),
            keyframes: Keyframes::default(),
            masks: Vec::new(),
            fx: Vec::new(),
            builtin: false,
        }
    }

    /// `kind` 트랙의 클립에 넣는 것이 있는지.
    pub fn applies_to(&self, kind: TrackKind) -> bool {
        let a = self.fixed.attributes(kind);
        a.motion
            || a.opacity
            || a.volume
            || a.channel_volume
            || a.panner
            || self.fx.iter().any(|f| f.kind.track() == kind)
    }

    /// 담은 효과의 이름들(효과 컨트롤 순서, 한국어 원문).
    pub fn effect_names(&self) -> Vec<&'static str> {
        let f = self.fixed;
        let mut names: Vec<&'static str> = [
            (f.motion, tn!("모션")),
            (f.opacity, tn!("불투명도")),
            (f.volume, tn!("볼륨")),
            (f.channel_volume, tn!("채널 볼륨")),
            (f.panner, tn!("패너")),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect();
        names.extend(self.fx.iter().map(|fx| fx.kind.name()));
        names
    }

    /// 영상 클립에서 움직이는 구간: 비디오 쪽(모션·불투명도와 비디오 효과) 키프레임의 가장 이른 시각과 늦은 시각
    /// (클립 시작에서 잰 원본 시각). 키프레임이 없으면 `None`이다.
    pub fn video_key_span(&self) -> Option<(Tick, Tick)> {
        let motion = [
            Property::Position,
            Property::Scale,
            Property::Rotation,
            Property::ScaleWidth,
            Property::Anchor,
        ];
        let fixed = motion
            .iter()
            .filter(|_| self.fixed.motion)
            .chain(std::iter::once(&Property::Opacity).filter(|_| self.fixed.opacity))
            .flat_map(|p| self.keyframes.of(*p));
        let fx = self
            .fx
            .iter()
            .filter(|f| f.kind.track() == TrackKind::Video)
            .flat_map(|f| f.keys.values().flatten());
        fixed.chain(fx).map(|k| k.at).fold(None, |span, at| match span {
            None => Some((at, at)),
            Some((a, b)) => Some((a.min(at), b.max(at))),
        })
    }

    /// 폴더와 이름을 " ▸ "로 이은 것(사용자 사전 설정을 견주는 열쇠).
    pub fn path(&self) -> String {
        self.folder
            .iter()
            .chain(std::iter::once(&self.name))
            .cloned()
            .collect::<Vec<_>>()
            .join(" ▸ ")
    }

    /// 프레임 크기가 `frame`인 시퀀스에 맞춘 모션의 위치(값과 키프레임).
    fn scaled(&self, frame: (u32, u32)) -> (Effects, Vec<Keyframe>) {
        let (fx, fy) = (f64::from(self.frame.0.max(1)), f64::from(self.frame.1.max(1)));
        let (sx, sy) = (f64::from(frame.0) / fx, f64::from(frame.1) / fy);
        let fit = |(x, y): (i32, i32)| ((f64::from(x) * sx).round() as i32, (f64::from(y) * sy).round() as i32);
        let mut effects = self.effects;
        effects.position = effects.position.map(fit);
        let keys = self
            .keyframes
            .of(Property::Position)
            .iter()
            .map(|k| Keyframe {
                value: fit(k.value),
                ..*k
            })
            .collect();
        (effects, keys)
    }
}

/// 효과 컨트롤 ▸ 사전 설정 저장…: `clip`의 고정 효과 `fixed`(클립의 트랙에 있는 것만)와 `fx`번째 적용한
/// 효과들을 담는다(기본 사운드 패널이 관리하는 효과는 빼고). `frame`은 시퀀스의 프레임 크기다. 이름과 설명,
/// 유형은 비어 있다.
pub fn capture(
    clip: &Clip,
    kind: TrackKind,
    fixed: Fixed,
    fx: &[usize],
    rate: FrameRate,
    frame: (u32, u32),
) -> EffectPreset {
    let start = clip.source_in;
    let rel = |at: Tick| Tick(at.0 - start.0);
    let what = fixed.attributes(kind);
    let mut preset = EffectPreset::new(String::new());
    preset.length = Tick(clip.source_out(rate).0 - start.0);
    preset.frame = frame;
    preset.fixed = Fixed {
        motion: what.motion,
        opacity: what.opacity,
        volume: what.volume,
        channel_volume: what.channel_volume,
        panner: what.panner,
    };
    for p in copy_fixed(&mut preset.effects, &clip.effects, &what) {
        *preset.keyframes.of_mut(p) = moved(clip.keyframes.of(p), &rel);
    }
    if what.opacity {
        preset.masks = moved_masks(&clip.masks, &rel);
    }
    preset.fx = fx
        .iter()
        .filter_map(|i| clip.fx.get(*i))
        .filter(|f| !f.essential)
        .map(|f| {
            let mut f = f.clone();
            for keys in f.keys.values_mut() {
                *keys = moved(keys, &rel);
            }
            f
        })
        .collect();
    preset
}

impl Sequence {
    /// 효과 패널의 사전 설정을 고른 클립들(연결 클립 포함)에 적용한다. 받을 것이 있는 클립이 없으면 거부한다.
    pub fn apply_preset(&mut self, clips: &[ClipId], preset: &EffectPreset) -> Result<(), EditError> {
        let targets = self.with_links(clips)?;
        let rate = self.frame_rate();
        let output = self.output();
        let (effects, position) = preset.scaled((output.width, output.height));
        let mut keyframes = preset.keyframes.clone();
        *keyframes.of_mut(Property::Position) = position;
        self.transaction(|seq| {
            let mut changed = false;
            for id in targets {
                let (track, _) = seq.clip(id).ok_or(EditError::ClipNotFound(id))?;
                let (kind, track) = (track.kind, track.id);
                if seq.unlocked(track).is_err() || !preset.applies_to(kind) {
                    continue;
                }
                let clip = seq
                    .track_mut(track)
                    .and_then(|t| t.clip_mut(id))
                    .ok_or(EditError::ClipNotFound(id))?;
                let span = (clip.source_in, clip.source_out(rate));
                let place = |rel: Tick| preset.mode.place(rel, preset.length, span);
                let what = preset.fixed.attributes(kind);
                let masks = clip.masks.clone();
                let source = Source {
                    effects: &effects,
                    keyframes: &keyframes,
                    masks: &preset.masks,
                };
                set_fixed(clip, Some((source, &place)), &what);
                if preset.masks.is_empty() {
                    clip.masks = masks;
                }
                clip.fx
                    .extend(preset.fx.iter().filter(|f| f.kind.track() == kind).map(|f| {
                        let mut f = f.clone();
                        f.essential = false;
                        for keys in f.keys.values_mut() {
                            *keys = moved(keys, &place);
                        }
                        f
                    }));
                changed = true;
            }
            if changed {
                Ok(())
            } else {
                Err(EditError::NoClipForEffect)
            }
        })
    }
}

/// 사전 설정 미리보기([`crate::Project::preset_preview`]).
#[derive(Clone, Debug)]
pub struct PresetPreview {
    /// 클립에 사전 설정을 적용한 보는 시퀀스에서 그 클립의 구간만 남긴 계획(클립 시작이 0이다).
    pub plan: RenderPlan,
    /// 사전 설정이 움직이는 구간(계획의 프레임, 끝 포함). 움직이지 않으면 클립 가운데의 한 장이다.
    pub span: (SeqFrame, SeqFrame),
}

impl crate::Project {
    /// 보는 시퀀스의 영상 클립 `clip`에 `preset`을 적용했을 때의 미리보기(효과 사전 설정 패널). 시퀀스는 그대로다.
    /// 클립이 영상 클립이 아니거나 사전 설정에 영상 클립이 받을 것이 없으면 `None`이다.
    pub fn preset_preview(&self, clip: ClipId, preset: &EffectPreset) -> Option<PresetPreview> {
        let mut sequence = self.sequence()?.clone();
        let (track, _) = sequence.clip(clip)?;
        if track.kind != TrackKind::Video || !preset.applies_to(TrackKind::Video) {
            return None;
        }
        // 잠긴 트랙의 클립도 보여 준다.
        let track = track.id;
        sequence.track_mut(track)?.locked = false;
        sequence.apply_preset(&[clip], preset).ok()?;
        let rate = sequence.frame_rate();
        let (_, c) = sequence.clip(clip)?;
        let (t0, t1) = (c.source_in, c.source_out(rate));
        // 원본 시각을 클립 시작에서 잰 프레임으로(속도는 고르게 바뀐다고 본다).
        let frame = |at: Tick| {
            let rel = (at.0 - t0.0) as f64 / (t1.0 - t0.0).max(1) as f64;
            SeqFrame(((rel * c.frames as f64).round() as i64).clamp(0, (c.frames - 1).max(0)))
        };
        let span = match preset.video_key_span() {
            Some((a, b)) => {
                let place = |rel: Tick| preset.mode.place(rel, preset.length, (t0, t1));
                (frame(place(a)), frame(place(b)))
            }
            None => (SeqFrame(c.frames / 2), SeqFrame(c.frames / 2)),
        };
        let plan = self.plan_of(&sequence).ok()?.slice(c.start, c.end());
        Some(PresetPreview { plan, span })
    }
}

/// 앱에 들어 있는 사전 설정(우리가 정한 값). 폴더와 이름은 한국어 원문이다.
pub fn builtin_presets() -> Vec<EffectPreset> {
    let second = TICKS_PER_SECOND as i64;
    let length = Tick(10 * second);
    let key = |s: f64, value: (i32, i32)| Keyframe::new(Tick((s * second as f64).round() as i64), value);
    let preset = |folder: &'static str, name: &'static str, description: &'static str, mode: KeyframeMode| {
        let mut p = EffectPreset::new(name);
        p.folder = vec![folder.to_string()];
        p.description = description.to_string();
        p.mode = mode;
        p.length = length;
        p.builtin = true;
        p
    };
    // 가우시안 흐림 60 → 0(가장자리 픽셀 반복을 켜서 가장자리가 어두워지지 않게).
    let blur = |from: f64, to: f64, at: f64| {
        let mut fx = Fx::new(FxKind::GaussianBlur);
        fx.values[2] = 1;
        fx.keys.insert(
            0,
            vec![
                key(at, ((from * 10.0) as i32, 0)),
                key(at + 1.0, ((to * 10.0) as i32, 0)),
            ],
        );
        fx
    };
    // 모자이크: 큰 블록(가로 8 × 세로 5)과 블록이 보이지 않을 만큼 작은 블록(가로 4000 × 세로 2250) 사이.
    let mosaic = |coarse_first: bool, at: f64| {
        let mut fx = Fx::new(FxKind::Mosaic);
        let (coarse, fine) = ((8, 5), (4000, 2250));
        let (a, b) = if coarse_first { (coarse, fine) } else { (fine, coarse) };
        fx.keys.insert(0, vec![key(at, (a.0, 0)), key(at + 1.0, (b.0, 0))]);
        fx.keys.insert(1, vec![key(at, (a.1, 0)), key(at + 1.0, (b.1, 0))]);
        fx
    };
    let fade = |from: i32, to: i32, at: f64| {
        let mut keys = Keyframes::default();
        *keys.of_mut(Property::Opacity) = vec![key(at, (from, 0)), key(at + 1.0, (to, 0))];
        keys
    };
    let mut presets = Vec::new();

    let mut p = preset(
        tn!("흐림"),
        tn!("흐림 인"),
        tn!("처음 1초 동안 흐린 화면이 또렷해집니다."),
        KeyframeMode::AnchorIn,
    );
    p.fx.push(blur(60.0, 0.0, 0.0));
    presets.push(p);
    let mut p = preset(
        tn!("흐림"),
        tn!("흐림 아웃"),
        tn!("마지막 1초 동안 화면이 흐려집니다."),
        KeyframeMode::AnchorOut,
    );
    p.fx.push(blur(0.0, 60.0, 9.0));
    presets.push(p);

    let mut p = preset(
        tn!("모자이크"),
        tn!("모자이크 인"),
        tn!("처음 1초 동안 큰 모자이크가 풀립니다."),
        KeyframeMode::AnchorIn,
    );
    p.fx.push(mosaic(true, 0.0));
    presets.push(p);
    let mut p = preset(
        tn!("모자이크"),
        tn!("모자이크 아웃"),
        tn!("마지막 1초 동안 화면이 모자이크로 덮입니다."),
        KeyframeMode::AnchorOut,
    );
    p.fx.push(mosaic(false, 9.0));
    presets.push(p);

    let mut p = preset(
        tn!("페이드"),
        tn!("페이드 인"),
        tn!("처음 1초 동안 불투명도가 0%에서 100%가 됩니다."),
        KeyframeMode::AnchorIn,
    );
    p.fixed.opacity = true;
    p.keyframes = fade(0, 1000, 0.0);
    presets.push(p);
    let mut p = preset(
        tn!("페이드"),
        tn!("페이드 아웃"),
        tn!("마지막 1초 동안 불투명도가 100%에서 0%가 됩니다."),
        KeyframeMode::AnchorOut,
    );
    p.fixed.opacity = true;
    p.keyframes = fade(1000, 0, 9.0);
    presets.push(p);

    // PiP: 35%로 줄여 가장자리에서 48픽셀 떨어진 구석에 둔다(1920×1080 기준, 0.1 단위).
    for (name, description, position) in [
        (
            tn!("PiP 35% 오른쪽 위"),
            tn!("35%로 줄여 오른쪽 위 구석에 둡니다."),
            (15_360, 2_370),
        ),
        (
            tn!("PiP 35% 왼쪽 아래"),
            tn!("35%로 줄여 왼쪽 아래 구석에 둡니다."),
            (3_840, 8_430),
        ),
    ] {
        let mut p = preset(tn!("PiP"), name, description, KeyframeMode::Scale);
        p.fixed.motion = true;
        p.effects.scale = 350;
        p.effects.position = Some(position);
        presets.push(p);
    }

    let mut p = preset(
        tn!("움직임"),
        tn!("천천히 확대"),
        tn!("클립 길이 동안 100%에서 115%로 천천히 커집니다."),
        KeyframeMode::Scale,
    );
    p.fixed.motion = true;
    *p.keyframes.of_mut(Property::Scale) = vec![key(0.0, (1000, 0)), key(10.0, (1150, 0))];
    presets.push(p);

    let mut p = preset(
        tn!("스타일"),
        tn!("부드러운 비네트"),
        tn!("가장자리를 부드럽게 어둡게 합니다."),
        KeyframeMode::Scale,
    );
    let mut vignette = Fx::new(FxKind::Vignette);
    vignette.values = vec![-600, 400, 0, 700, 0];
    p.fx.push(vignette);
    presets.push(p);
    presets
}

/// 사전 설정 파일.
#[derive(Serialize, Deserialize)]
struct PresetFile {
    format: String,
    version: u32,
    presets: Vec<EffectPreset>,
}

/// 사전 설정들을 파일 내용으로 쓴다.
pub fn write_file(presets: &[EffectPreset]) -> String {
    let file = PresetFile {
        format: FILE_FORMAT.into(),
        version: VERSION,
        presets: presets.to_vec(),
    };
    serde_json::to_string_pretty(&file).expect("presets serialize")
}

/// 우리 사전 설정 파일을 읽는다. 다른 형식이나 더 새 버전은 받지 않고, 값은 받을 수 있는 범위로 맞춘다.
pub fn read_file(bytes: &[u8]) -> Result<Vec<EffectPreset>, String> {
    let file: PresetFile = serde_json::from_slice(bytes).map_err(|e| tf!("프리셋 파일을 읽지 못했습니다: {e}", e))?;
    if file.format != FILE_FORMAT {
        return Err(t!("Katarina 프리셋 파일이 아닙니다.").into());
    }
    if file.version > VERSION {
        return Err(t!("더 새 버전의 Katarina가 만든 프리셋 파일입니다.").into());
    }
    Ok(file
        .presets
        .into_iter()
        .filter(|p| !p.name.trim().is_empty())
        .map(|mut p| {
            for fx in &mut p.fx {
                let (kind, params) = (fx.kind, fx.kind.params());
                fx.values.truncate(params.len());
                for (value, param) in fx.values.iter_mut().zip(params) {
                    *value = param.clamp(*value);
                }
                fx.keys
                    .retain(|i, keys| kind.animates(*i) && *i < params.len() && !keys.is_empty());
                for (i, keys) in &mut fx.keys {
                    for k in keys.iter_mut() {
                        k.value.0 = params[*i].clamp(k.value.0);
                    }
                    keys.sort_by_key(|k| k.at);
                }
            }
            p
        })
        .collect())
}
