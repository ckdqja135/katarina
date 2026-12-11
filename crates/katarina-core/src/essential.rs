//! 기본 사운드(FilmCraft `crates/project/src/essential.rs`, `crates/engine/src/essential_sound.rs`,
//! `crates/audio-dsp/src/ducking.rs`): 클립의 오디오 유형(대화·음악·효과음·앰비언스), 유형마다의 설정과 사전 설정, 그리고
//! 그 설정이 평범한 클립 데이터가 되는 규칙.
//!
//! 패널은 소리를 직접 바꾸지 않는다. 컨트롤마다 다음 가운데 하나가 되므로 재생과 내보내기는 따로 할 일이 없다.
//! 1. `essential` 표시가 붙은 클립 효과([`Fx::essential`]). 효과 컨트롤에 보이고 키프레임을 가질 수 있다. 럼블 감소는
//!    하이패스, 노이즈 감소는 노이즈 제거, 험 제거는 험 제거, 치찰음 제거는 디에서, 다이내믹은 다이내믹 처리, EQ는
//!    파라메트릭 이퀄라이저, 음성 향상은 음성 향상, 스테레오 폭은 스테레오 폭, 잔향은 스튜디오 리버브다.
//! 2. 클립 게인(라우드니스 자동 일치의 게인).
//! 3. 볼륨 레벨(클립 볼륨은 오프셋이다)과 패너 밸런스(효과음의 팬).
//! 4. 볼륨 키프레임(더킹).
//!
//! 잔향 감소(FilmCraft의 DeReverb)는 FFmpeg로 충실히 만들 길이 없어 효과가 없다. 설정은 남지만(사전 설정 "울리는 목소리
//! 건조하게"도 켠다) 패널에 줄이 없고 소리를 바꾸지 않는다.
//!
//! 바뀔 때마다 [`apply`]가 클립을 설정에 맞춘다. 없는 효과는 정해진 순서로 넣고, 꺼진 칸의 효과는 빼고, 끈 구역의 효과는
//! 남긴 채 끈다. 바뀐 값만 쓰므로(키프레임이 있는 매개변수는 재생 헤드 자리의 키프레임) 효과 컨트롤에서 직접 찍은
//! 키프레임은 다른 슬라이더를 움직여도 남는다.
//!
//! 값은 다른 Katarina 값처럼 0.1 단위 정수다. 양 0–10은 0–100, dB·LUFS·감도·팬은 0.1 단위, 페이드는 ms다.

use katarina_i18n::{t, tc, tn};
use serde::{Deserialize, Serialize};

use crate::edit::EditError;
use crate::effects::{BALANCE_RANGE, Effects, GAIN_RANGE, Keyframe, Property, VOLUME_RANGE};
use crate::fx::{Fx, FxKind};
use crate::model::{ClipId, MediaKind};
use crate::project::Project;
use crate::render::{RenderError, RenderPlan};
use crate::time::{FrameRate, SeqFrame, TICKS_PER_SECOND, Tick};
use crate::timeline::{Clip, MixStrip, Sequence, TrackChannels};

/// 클립의 오디오 유형.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AudioType {
    Dialogue,
    Music,
    #[serde(rename = "SFX")]
    Sfx,
    Ambience,
}

impl AudioType {
    pub const ALL: [AudioType; 4] = [
        AudioType::Dialogue,
        AudioType::Music,
        AudioType::Sfx,
        AudioType::Ambience,
    ];

    /// 이름(FilmCraft 한국어).
    pub fn name(self) -> &'static str {
        match self {
            AudioType::Dialogue => t!("대화"),
            AudioType::Music => t!("음악"),
            AudioType::Sfx => t!("효과음"),
            AudioType::Ambience => t!("앰비언스"),
        }
    }

    /// 패널에 보이는 구역(차례대로).
    pub fn sections(self) -> &'static [Section] {
        match self {
            AudioType::Dialogue => &[Section::Loudness, Section::Repair, Section::Clarity, Section::Creative],
            AudioType::Music => &[Section::Loudness, Section::Duration, Section::Ducking],
            AudioType::Sfx => &[Section::Loudness, Section::Creative, Section::Pan],
            AudioType::Ambience => &[Section::Loudness, Section::Creative, Section::Ducking],
        }
    }

    pub fn has(self, section: Section) -> bool {
        self.sections().contains(&section)
    }

    /// 라우드니스 자동 일치의 목표(0.1 LUFS, FilmCraft 설정의 기본값).
    pub fn loudness_target(self) -> i32 {
        match self {
            AudioType::Dialogue => -230,
            AudioType::Music => -250,
            AudioType::Sfx => -210,
            AudioType::Ambience => -300,
        }
    }

    /// 유형 지정의 작업 내역 이름(FilmCraft "Set Audio Type to {type}", 한국어가 없어 새로 지었다).
    pub fn assign_label(self) -> &'static str {
        match self {
            AudioType::Dialogue => t!("오디오 유형을 대화로 지정"),
            AudioType::Music => t!("오디오 유형을 음악으로 지정"),
            AudioType::Sfx => t!("오디오 유형을 효과음으로 지정"),
            AudioType::Ambience => t!("오디오 유형을 앰비언스로 지정"),
        }
    }
}

/// 패널의 접히는 구역.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Loudness,
    Repair,
    Clarity,
    Creative,
    Ducking,
    Duration,
    Pan,
}

impl Section {
    pub fn name(self) -> &'static str {
        match self {
            Section::Loudness => t!("라우드니스"),
            Section::Repair => tc!("essential", "복구"),
            Section::Clarity => t!("명료도"),
            Section::Creative => t!("크리에이티브"),
            Section::Ducking => t!("더킹"),
            Section::Duration => tc!("essential", "길이"),
            Section::Pan => t!("팬"),
        }
    }

    /// 켜고 끄는 단추가 있는지(길이는 없다).
    pub fn has_switch(self) -> bool {
        self != Section::Duration
    }

    /// 처음에 펼쳐져 있는지(라우드니스·팬·길이는 접혀 있다).
    pub fn open_by_default(self) -> bool {
        !matches!(self, Section::Loudness | Section::Pan | Section::Duration)
    }
}

/// 켜기와 양(0–10, 0.1 단위로 0–100)의 한 칸.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Slot {
    pub on: bool,
    pub amount: i32,
}

impl Slot {
    const fn off(amount: i32) -> Self {
        Slot { on: false, amount }
    }

    const fn at(amount: i32) -> Self {
        Slot { on: true, amount }
    }
}

/// 켜기와 양이 있는 칸.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SlotId {
    Noise,
    Rumble,
    DeHum,
    DeEss,
    /// 잔향 감소(효과가 없어 패널에 보이지 않는다).
    DeReverb,
    Dynamics,
    Eq,
    /// 음성 향상(양은 믹스).
    Enhance,
    /// 크리에이티브의 잔향.
    Reverb,
    /// 스테레오 폭(앰비언스만).
    Width,
}

impl SlotId {
    pub fn name(self) -> &'static str {
        match self {
            SlotId::Noise => t!("노이즈 감소"),
            SlotId::Rumble => t!("럼블 감소"),
            SlotId::DeHum => t!("험 제거"),
            SlotId::DeEss => t!("치찰음 제거"),
            SlotId::DeReverb => t!("잔향 감소"),
            SlotId::Dynamics => t!("다이내믹"),
            SlotId::Eq => "EQ",
            SlotId::Enhance => t!("음성 향상"),
            SlotId::Reverb => t!("잔향"),
            SlotId::Width => t!("스테레오 폭"),
        }
    }
}

/// 라우드니스 구역: 마지막 자동 일치의 값.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Loudness {
    pub enabled: bool,
    /// 마지막 자동 일치가 잰 통합 음량(0.1 LUFS, 일치 게인 전).
    pub measured: Option<i32>,
    /// 마지막 자동 일치의 목표(0.1 LUFS).
    pub target: Option<i32>,
    /// 일치 게인(0.1 dB). 구역이 켜져 있는 동안 클립 게인에 들어 있다.
    pub gain: i32,
}

impl Default for Loudness {
    fn default() -> Self {
        Loudness {
            enabled: true,
            measured: None,
            target: None,
            gain: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Repair {
    pub enabled: bool,
    pub noise: Slot,
    pub rumble: Slot,
    pub dehum: Slot,
    /// 험 제거의 전원 주파수(50·60 Hz).
    pub hum_hz: u32,
    pub deess: Slot,
    /// 잔향 감소(효과가 없다).
    pub reverb: Slot,
}

impl Default for Repair {
    fn default() -> Self {
        Repair {
            enabled: true,
            noise: Slot::off(50),
            rumble: Slot::off(50),
            dehum: Slot::off(50),
            hum_hz: 60,
            deess: Slot::off(50),
            reverb: Slot::off(50),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Clarity {
    pub enabled: bool,
    pub dynamics: Slot,
    pub eq: Slot,
    /// EQ 사전 설정([`EQ_PRESETS`]의 이름).
    pub eq_preset: String,
    /// 음성 향상: 양은 믹스다.
    pub enhance: Slot,
    /// 음성 향상의 음색(0 저음, 1 고음).
    pub enhance_tone: u32,
}

impl Default for Clarity {
    fn default() -> Self {
        Clarity {
            enabled: true,
            dynamics: Slot::off(50),
            eq: Slot::off(50),
            eq_preset: EQ_PRESETS[0].name.into(),
            enhance: Slot::off(100),
            enhance_tone: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Creative {
    pub enabled: bool,
    pub reverb: Slot,
    /// 잔향 사전 설정([`REVERB_PRESETS`]의 이름).
    pub reverb_preset: String,
    /// 스테레오 폭(앰비언스): 0–10이 100–200 %.
    pub width: Slot,
}

impl Default for Creative {
    fn default() -> Self {
        Creative {
            enabled: true,
            reverb: Slot::off(50),
            reverb_preset: REVERB_PRESETS[0].name.into(),
            width: Slot::off(50),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Ducking {
    pub enabled: bool,
    /// 이 유형의 클립 아래로 더킹한다.
    pub against: Vec<AudioType>,
    /// 유형이 없는 클립 아래로도 더킹한다.
    pub against_untyped: bool,
    /// 감도(0.1 단위, 0–100): 얼마나 작은 소리까지 트리거로 셀지.
    pub sensitivity: i32,
    /// 줄이는 양(0.1 dB, −400–0).
    pub reduce: i32,
    /// 페이드 길이(ms, 0–5000).
    pub fade: i32,
}

impl Default for Ducking {
    fn default() -> Self {
        Ducking {
            enabled: false,
            against: vec![AudioType::Dialogue],
            against_untyped: false,
            sensitivity: 60,
            reduce: -150,
            fade: 800,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Pan {
    pub enabled: bool,
    /// 0.1 단위, −1000(왼쪽)–1000(오른쪽).
    pub value: i32,
}

/// 클립 볼륨(패널 아래): 켜져 있는 동안 볼륨 레벨에 더하는 오프셋.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipVolume {
    pub on: bool,
    /// 0.1 dB, −960–150.
    pub level: i32,
}

/// 클립 하나의 기본 사운드 설정.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EssentialSound {
    pub kind: AudioType,
    /// 마지막으로 적용한 사전 설정의 이름. 손으로 바꾸면 비고, 패널은 "(사용자 정의)"를 보인다.
    #[serde(default)]
    pub preset: String,
    #[serde(default)]
    pub loudness: Loudness,
    #[serde(default)]
    pub repair: Repair,
    #[serde(default)]
    pub clarity: Clarity,
    #[serde(default)]
    pub creative: Creative,
    #[serde(default)]
    pub ducking: Ducking,
    #[serde(default)]
    pub pan: Pan,
    #[serde(default)]
    pub volume: ClipVolume,
    /// 클립 음소거: 재생과 내보내기에서 들리지 않는다.
    #[serde(default)]
    pub mute: bool,
}

/// 기본값 사전 설정의 이름(한국어 그대로, 보일 때 옮긴다).
pub const DEFAULT_PRESET: &str = tn!("(기본값)");

/// 기본 사운드 설정 하나의 변경(패널의 컨트롤 하나).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Setting {
    /// 구역의 켜기(길이 구역은 켜기가 없다).
    Section(Section, bool),
    SlotOn(SlotId, bool),
    /// 칸의 양(0.1 단위, 0–100).
    Amount(SlotId, i32),
    /// 험 제거의 전원 주파수(50·60 Hz).
    HumHz(u32),
    EqPreset(String),
    ReverbPreset(String),
    /// 음성 향상의 음색(0 저음, 1 고음).
    EnhanceTone(u32),
    DuckAgainst(Vec<AudioType>),
    DuckUntagged(bool),
    /// 0.1 단위, 0–100.
    Sensitivity(i32),
    /// 0.1 dB, −400–0.
    Reduce(i32),
    /// ms, 0–5000.
    Fade(i32),
    /// 0.1 단위, ±1000.
    Pan(i32),
    VolumeOn(bool),
    /// 0.1 dB, −960–150.
    VolumeLevel(i32),
    Mute(bool),
}

impl EssentialSound {
    /// 유형의 기본 설정.
    pub fn new(kind: AudioType) -> Self {
        let mut ducking = Ducking::default();
        if kind == AudioType::Ambience {
            ducking.reduce = -100;
        }
        EssentialSound {
            kind,
            preset: DEFAULT_PRESET.into(),
            loudness: Loudness::default(),
            repair: Repair::default(),
            clarity: Clarity::default(),
            creative: Creative::default(),
            ducking,
            pan: Pan::default(),
            volume: ClipVolume::default(),
            mute: false,
        }
    }

    /// 구역의 켜기(길이 구역은 `None`).
    pub fn section_on(&self, section: Section) -> Option<bool> {
        Some(match section {
            Section::Loudness => self.loudness.enabled,
            Section::Repair => self.repair.enabled,
            Section::Clarity => self.clarity.enabled,
            Section::Creative => self.creative.enabled,
            Section::Ducking => self.ducking.enabled,
            Section::Pan => self.pan.enabled,
            Section::Duration => return None,
        })
    }

    pub fn slot(&self, id: SlotId) -> Slot {
        match id {
            SlotId::Noise => self.repair.noise,
            SlotId::Rumble => self.repair.rumble,
            SlotId::DeHum => self.repair.dehum,
            SlotId::DeEss => self.repair.deess,
            SlotId::DeReverb => self.repair.reverb,
            SlotId::Dynamics => self.clarity.dynamics,
            SlotId::Eq => self.clarity.eq,
            SlotId::Enhance => self.clarity.enhance,
            SlotId::Reverb => self.creative.reverb,
            SlotId::Width => self.creative.width,
        }
    }

    fn slot_mut(&mut self, id: SlotId) -> &mut Slot {
        match id {
            SlotId::Noise => &mut self.repair.noise,
            SlotId::Rumble => &mut self.repair.rumble,
            SlotId::DeHum => &mut self.repair.dehum,
            SlotId::DeEss => &mut self.repair.deess,
            SlotId::DeReverb => &mut self.repair.reverb,
            SlotId::Dynamics => &mut self.clarity.dynamics,
            SlotId::Eq => &mut self.clarity.eq,
            SlotId::Enhance => &mut self.clarity.enhance,
            SlotId::Reverb => &mut self.creative.reverb,
            SlotId::Width => &mut self.creative.width,
        }
    }

    /// 설정 하나를 바꾼다. 값은 범위 안으로 맞추고, 없는 EQ·잔향 사전 설정은 거부한다. 사전 설정·클립 볼륨·음소거 밖의
    /// 변경은 사전 설정 이름을 지운다(FilmCraft와 같다).
    pub fn set(&mut self, setting: &Setting) -> Result<(), EditError> {
        match setting {
            Setting::Section(section, on) => match section {
                Section::Loudness => self.loudness.enabled = *on,
                Section::Repair => self.repair.enabled = *on,
                Section::Clarity => self.clarity.enabled = *on,
                Section::Creative => self.creative.enabled = *on,
                Section::Ducking => self.ducking.enabled = *on,
                Section::Pan => self.pan.enabled = *on,
                Section::Duration => return Err(EditError::Unchanged),
            },
            Setting::SlotOn(id, on) => self.slot_mut(*id).on = *on,
            Setting::Amount(id, amount) => self.slot_mut(*id).amount = *amount,
            Setting::HumHz(hz) => self.repair.hum_hz = *hz,
            Setting::EqPreset(name) => {
                self.clarity.eq_preset = eq_preset(name).ok_or(EditError::UnknownPreset)?.name.into();
            }
            Setting::ReverbPreset(name) => {
                self.creative.reverb_preset = reverb_preset(name).ok_or(EditError::UnknownPreset)?.name.into();
            }
            Setting::EnhanceTone(tone) => self.clarity.enhance_tone = *tone,
            Setting::DuckAgainst(kinds) => {
                let mut against: Vec<AudioType> = Vec::new();
                for k in kinds {
                    if !against.contains(k) {
                        against.push(*k);
                    }
                }
                self.ducking.against = against;
            }
            Setting::DuckUntagged(on) => self.ducking.against_untyped = *on,
            Setting::Sensitivity(v) => self.ducking.sensitivity = *v,
            Setting::Reduce(v) => self.ducking.reduce = *v,
            Setting::Fade(v) => self.ducking.fade = *v,
            Setting::Pan(v) => self.pan.value = *v,
            Setting::VolumeOn(on) => self.volume.on = *on,
            Setting::VolumeLevel(v) => self.volume.level = *v,
            Setting::Mute(on) => self.mute = *on,
        }
        self.clamp();
        if !matches!(
            setting,
            Setting::VolumeOn(_) | Setting::VolumeLevel(_) | Setting::Mute(_)
        ) {
            self.preset.clear();
        }
        Ok(())
    }

    fn clamp(&mut self) {
        for id in [
            SlotId::Noise,
            SlotId::Rumble,
            SlotId::DeHum,
            SlotId::DeEss,
            SlotId::DeReverb,
            SlotId::Dynamics,
            SlotId::Eq,
            SlotId::Enhance,
            SlotId::Reverb,
            SlotId::Width,
        ] {
            let slot = self.slot_mut(id);
            slot.amount = slot.amount.clamp(0, 100);
        }
        self.repair.hum_hz = if self.repair.hum_hz < 55 { 50 } else { 60 };
        self.clarity.enhance_tone = self.clarity.enhance_tone.min(1);
        self.ducking.sensitivity = self.ducking.sensitivity.clamp(0, 100);
        self.ducking.reduce = self.ducking.reduce.clamp(-400, 0);
        self.ducking.fade = self.ducking.fade.clamp(0, 5000);
        self.pan.value = self.pan.value.clamp(BALANCE_RANGE.0, BALANCE_RANGE.1);
        self.volume.level = self.volume.level.clamp(-960, 150);
        self.loudness.gain = self.loudness.gain.clamp(GAIN_RANGE.0, GAIN_RANGE.1);
    }

    /// 이 설정이 클립 게인에 넣는 값(0.1 dB): 라우드니스가 켜져 있으면 일치 게인.
    pub fn loudness_gain(&self) -> i32 {
        if self.loudness.enabled { self.loudness.gain } else { 0 }
    }

    /// 볼륨 레벨에 더하는 오프셋(0.1 dB).
    pub fn volume_offset(&self) -> i32 {
        if self.volume.on { self.volume.level } else { 0 }
    }

    /// 패너 밸런스(0.1 단위). 팬 구역이 없는 유형은 `None`.
    pub fn pan_value(&self) -> Option<i32> {
        self.kind
            .has(Section::Pan)
            .then_some(if self.pan.enabled { self.pan.value } else { 0 })
    }

    /// 사전 설정으로 저장할 설정: 잰 라우드니스, 클립 볼륨, 음소거는 담지 않는다(FilmCraft와 같다).
    pub fn for_preset(&self, name: &str) -> EssentialSound {
        EssentialSound {
            preset: name.to_string(),
            loudness: Loudness {
                enabled: self.loudness.enabled,
                ..Loudness::default()
            },
            volume: ClipVolume::default(),
            mute: false,
            ..self.clone()
        }
    }

    /// 이 설정이 부르는 클립 효과들(처리 순서, `essential` 표시와 값이 붙은 것).
    pub fn effects(&self) -> Vec<Fx> {
        let mut out = Vec::new();
        let mut push = |kind: FxKind, on: bool, values: &[(usize, f64)]| {
            let mut fx = Fx::new(kind);
            fx.essential = true;
            fx.enabled = on;
            let params = kind.params();
            for (index, value) in values {
                fx.values[*index] = params[*index].clamp(value.round() as i32);
            }
            out.push(fx);
        };
        // 양 0–10.
        let a = |slot: Slot| f64::from(slot.amount) / 10.0;
        let kind = self.kind;
        if kind.has(Section::Repair) {
            let r = &self.repair;
            if r.rumble.on {
                push(FxKind::Highpass, r.enabled, &[(0, rumble_cutoff(r.rumble.amount))]);
            }
            if r.noise.on {
                // 양(%, 소수 한 자리).
                push(FxKind::DeNoise, r.enabled, &[(0, a(r.noise) * 100.0)]);
            }
            if r.dehum.on {
                // 주파수(0 50 Hz, 1 60 Hz), 게인(dB, 소수 한 자리). 배음 수 5, Q 30은 기본값이다.
                push(
                    FxKind::DeHummer,
                    r.enabled,
                    &[(0, f64::from(u8::from(r.hum_hz == 60))), (1, -a(r.dehum) * 80.0)],
                );
            }
            if r.deess.on {
                // 임계값, 최대 감소량(dB, 소수 한 자리). 주파수 6000 Hz는 기본값이다.
                let x = a(r.deess);
                push(
                    FxKind::DeEsser,
                    r.enabled,
                    &[(1, (-6.0 - x * 1.2) * 10.0), (2, x * 2.4 * 10.0)],
                );
            }
        }
        if kind.has(Section::Clarity) {
            let c = &self.clarity;
            if c.dynamics.on {
                // 임계값(dB), 비율, 어택 5 ms(소수 한 자리), 릴리스 120 ms.
                let x = a(c.dynamics);
                push(
                    FxKind::DynamicsProcessing,
                    c.enabled,
                    &[
                        (0, (-12.0 - x * 2.4) * 10.0),
                        (1, (1.5 + x * 0.45) * 10.0),
                        (2, 50.0),
                        (3, 120.0),
                    ],
                );
            }
            if c.eq.on {
                // 로우 셸프, 밴드 3, 하이 셸프의 주파수·게인(·Q). 나머지 밴드는 0 dB 그대로다.
                let p = eq_preset(&c.eq_preset).unwrap_or(&EQ_PRESETS[0]);
                let s = a(c.eq) / 10.0;
                push(
                    FxKind::ParametricEq,
                    c.enabled,
                    &[
                        (EQ_LOW + 1, p.low.0),
                        (EQ_LOW + 2, p.low.1 * s * 10.0),
                        (EQ_MID + 1, p.mid.0),
                        (EQ_MID + 2, p.mid.1 * s * 10.0),
                        (EQ_MID + 3, p.mid_q * 100.0),
                        (EQ_HIGH + 1, p.high.0),
                        (EQ_HIGH + 2, p.high.1 * s * 10.0),
                    ],
                );
            }
            if c.enhance.on {
                // 믹스(%, 소수 한 자리), 음성(저음·고음).
                push(
                    FxKind::EnhanceSpeech,
                    c.enabled,
                    &[(0, a(c.enhance) * 100.0), (1, f64::from(c.enhance_tone))],
                );
            }
        }
        if kind.has(Section::Creative) {
            let c = &self.creative;
            if c.width.on && kind == AudioType::Ambience {
                push(FxKind::StereoWidth, c.enabled, &[(0, 100.0 + a(c.width) * 10.0)]);
            }
            if c.reverb.on {
                // 공간 크기·감쇠·고주파 감쇠는 사전 설정, 드라이 100 %, 웻 8a %(소수 한 자리).
                let p = reverb_preset(&c.reverb_preset).unwrap_or(&REVERB_PRESETS[0]);
                push(
                    FxKind::StudioReverb,
                    c.enabled,
                    &[
                        (0, p.room * 10.0),
                        (1, p.decay * 10.0),
                        (2, p.damping * 10.0),
                        (3, 1000.0),
                        (4, a(c.reverb) * 80.0),
                    ],
                );
            }
        }
        out
    }
}

/// 파라메트릭 이퀄라이저에서 로우 셸프·밴드 3·하이 셸프의 "켬" 매개변수 자리(그 뒤로 주파수, 게인, Q).
const EQ_LOW: usize = 4;
const EQ_MID: usize = 16;
const EQ_HIGH: usize = 28;

/// 럼블 감소의 양(0.1 단위)을 하이패스 차단 주파수(30–150 Hz)로.
pub fn rumble_cutoff(amount: i32) -> f64 {
    30.0 + f64::from(amount) * 1.2
}

/// 기본 사운드가 다루는 효과의 처리 순서(FilmCraft와 같다. 잔향 감소는 효과가 없어 빠졌다).
const EFFECT_ORDER: [FxKind; 9] = [
    FxKind::Highpass,
    FxKind::DeNoise,
    FxKind::DeHummer,
    FxKind::DeEsser,
    FxKind::DynamicsProcessing,
    FxKind::ParametricEq,
    FxKind::EnhanceSpeech,
    FxKind::StereoWidth,
    FxKind::StudioReverb,
];

fn rank(kind: FxKind) -> usize {
    EFFECT_ORDER
        .iter()
        .position(|k| *k == kind)
        .unwrap_or(EFFECT_ORDER.len())
}

/// `at`(원본 시각)의 키프레임을 만들거나 고친다. 새 키프레임은 앞 키프레임의 보간을 받는다.
fn put_key(keys: &mut Vec<Keyframe>, at: Tick, value: i32) {
    match keys.binary_search_by_key(&at, |k| k.at) {
        Ok(i) => keys[i].value = (value, 0),
        Err(i) => {
            let interp = i
                .checked_sub(1)
                .map_or(crate::keyframe::Interp::Linear, |p| keys[p].interp);
            keys.insert(
                i,
                Keyframe {
                    interp,
                    ..Keyframe::new(at, (value, 0))
                },
            );
        }
    }
}

/// 효과의 매개변수 하나를 쓴다: 키프레임이 있으면 `at`의 키프레임, 아니면 고정 값.
fn write_param(fx: &mut Fx, index: usize, value: i32, at: Tick) {
    match fx.keys.get_mut(&index).filter(|k| !k.is_empty()) {
        Some(keys) => put_key(keys, at, value),
        None => {
            let n = fx.kind.params().len();
            if fx.values.len() < n {
                fx.values = (0..n).map(|i| fx.value(i)).collect();
            }
            fx.values[index] = value;
        }
    }
}

/// 클립의 기본 사운드 효과, 클립 게인, 볼륨, 패너를 `clip.essential`에 맞춘다. `old`는 바꾸기 전 설정(없으면 아무것도
/// 적용되지 않았다), `at`은 바뀐 값을 쓰는 원본 시각(재생 헤드)이다.
pub(crate) fn apply(clip: &mut Clip, old: Option<&EssentialSound>, at: Tick) {
    let new = clip.essential.clone();
    let want = new.as_ref().map(EssentialSound::effects).unwrap_or_default();
    let had = old.map(EssentialSound::effects).unwrap_or_default();
    // 더는 부르지 않는 효과를 뺀다.
    clip.fx
        .retain(|f| !f.essential || want.iter().any(|w| w.kind == f.kind));
    for w in &want {
        match clip.fx.iter().position(|f| f.essential && f.kind == w.kind) {
            Some(i) => {
                let prev = had.iter().find(|h| h.kind == w.kind);
                let fx = &mut clip.fx[i];
                fx.enabled = w.enabled;
                for (index, value) in w.values.iter().enumerate() {
                    if prev.is_none_or(|h| h.values[index] != *value) {
                        write_param(fx, index, *value, at);
                    }
                }
            }
            None => {
                // 순위가 낮은 마지막 기본 사운드 효과 뒤, 없으면 맨 앞(사용자 효과 앞).
                let r = rank(w.kind);
                let pos = clip
                    .fx
                    .iter()
                    .rposition(|f| f.essential && rank(f.kind) < r)
                    .map_or(0, |i| i + 1);
                clip.fx.insert(pos, w.clone());
            }
        }
    }
    // 클립 게인(자동 일치), 볼륨 오프셋, 팬은 바뀐 만큼만.
    let delta = |f: fn(&EssentialSound) -> i32| new.as_ref().map_or(0, f) - old.map_or(0, f);
    let gain = delta(EssentialSound::loudness_gain);
    if gain != 0 {
        clip.effects.gain = (clip.effects.gain + gain).clamp(GAIN_RANGE.0, GAIN_RANGE.1);
    }
    let offset = delta(EssentialSound::volume_offset);
    if offset != 0 {
        // 고정 값과 모든 키프레임에(더킹 모양을 지킨다). +15 dB에 막히면 일부를 잃는다(FilmCraft와 같다).
        let shift = |v: i32| (v + offset).clamp(VOLUME_RANGE.0, VOLUME_RANGE.1);
        clip.effects.volume = shift(clip.effects.volume);
        for k in &mut clip.keyframes.volume {
            k.value.0 = shift(k.value.0);
        }
    }
    let (p_old, p_new) = (
        old.and_then(EssentialSound::pan_value),
        new.as_ref().and_then(EssentialSound::pan_value),
    );
    if p_new != p_old {
        let value = p_new.unwrap_or(0);
        let keys = clip.keyframes.of_mut(Property::Balance);
        if keys.is_empty() {
            clip.effects.balance = value;
        } else {
            put_key(keys, at, value);
        }
    }
}

impl Clip {
    /// 기본 사운드에서 음소거한 클립인지(재생과 내보내기에서 들리지 않는다).
    pub fn is_sound_muted(&self) -> bool {
        self.essential.as_ref().is_some_and(|e| e.mute)
    }
}

// ------------------------------------------------------------------------------------- 사전 설정

/// 명료도 ▸ EQ의 사전 설정: 밴드마다 (주파수 Hz, 양 10에서의 게인 dB). 로우·하이는 셸프, 가운데는 Q가 있는 피크다.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EqPreset {
    /// 한국어 그대로인 이름(클립 설정에 남고 이름으로 찾는다). 보일 때 `katarina_i18n::t_dyn`으로 옮긴다.
    pub name: &'static str,
    pub low: (f64, f64),
    pub mid: (f64, f64),
    pub mid_q: f64,
    pub high: (f64, f64),
}

pub const EQ_PRESETS: &[EqPreset] = &[
    EqPreset {
        name: tn!("균형 잡힌 음성"),
        low: (120.0, -3.0),
        mid: (3000.0, 3.0),
        mid_q: 1.0,
        high: (10000.0, 2.0),
    },
    EqPreset {
        name: tn!("프레즌스 리프트"),
        low: (100.0, 0.0),
        mid: (4000.0, 5.0),
        mid_q: 0.8,
        high: (12000.0, 1.0),
    },
    EqPreset {
        name: tn!("따뜻한 음성"),
        low: (200.0, 3.0),
        mid: (3500.0, 1.5),
        mid_q: 1.0,
        high: (9000.0, -2.0),
    },
    EqPreset {
        name: tn!("탁한 소리 제거"),
        low: (100.0, -2.0),
        mid: (300.0, -6.0),
        mid_q: 1.4,
        high: (10000.0, 1.0),
    },
    EqPreset {
        name: tn!("거친 소리 완화"),
        low: (100.0, 0.0),
        mid: (3200.0, -5.0),
        mid_q: 1.2,
        high: (9000.0, -2.0),
    },
    EqPreset {
        name: tn!("밝은 공간"),
        low: (100.0, 0.0),
        mid: (3000.0, 1.0),
        mid_q: 1.0,
        high: (8000.0, 6.0),
    },
    EqPreset {
        name: tn!("라디오 음성"),
        low: (150.0, -10.0),
        mid: (2500.0, 6.0),
        mid_q: 1.0,
        high: (6000.0, -8.0),
    },
    EqPreset {
        name: tn!("전화"),
        low: (400.0, -18.0),
        mid: (1500.0, 6.0),
        mid_q: 0.7,
        high: (3500.0, -18.0),
    },
];

pub fn eq_preset(name: &str) -> Option<&'static EqPreset> {
    EQ_PRESETS.iter().find(|p| p.name == name)
}

/// 크리에이티브 ▸ 잔향의 사전 설정: 스튜디오 리버브의 공간 크기·감쇠·고주파 감쇠(%).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReverbPreset {
    /// 한국어 그대로인 이름([`EqPreset::name`]과 같다).
    pub name: &'static str,
    pub room: f64,
    pub decay: f64,
    pub damping: f64,
}

pub const REVERB_PRESETS: &[ReverbPreset] = &[
    ReverbPreset {
        name: tn!("작은 방"),
        room: 25.0,
        decay: 25.0,
        damping: 60.0,
    },
    ReverbPreset {
        name: tn!("따뜻한 방"),
        room: 40.0,
        decay: 35.0,
        damping: 80.0,
    },
    ReverbPreset {
        name: tn!("중형 룸"),
        room: 50.0,
        decay: 45.0,
        damping: 50.0,
    },
    ReverbPreset {
        name: tn!("밝은 스튜디오"),
        room: 45.0,
        decay: 40.0,
        damping: 15.0,
    },
    ReverbPreset {
        name: tn!("대형 홀"),
        room: 85.0,
        decay: 70.0,
        damping: 40.0,
    },
    ReverbPreset {
        name: tn!("석조 교회"),
        room: 100.0,
        decay: 92.0,
        damping: 30.0,
    },
    ReverbPreset {
        name: tn!("야외"),
        room: 90.0,
        decay: 15.0,
        damping: 70.0,
    },
];

pub fn reverb_preset(name: &str) -> Option<&'static ReverbPreset> {
    REVERB_PRESETS.iter().find(|p| p.name == name)
}

/// 한 유형의 이름 붙은 기본 사운드 설정.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundPreset {
    /// 이름. 내장 사전 설정은 한국어 그대로다(클립 설정에 남는다). 보일 때 `katarina_i18n::t_dyn`으로 옮긴다.
    pub name: String,
    /// 설정(유형은 `settings.kind`).
    pub settings: EssentialSound,
    /// 내장(지울 수 없다).
    pub builtin: bool,
}

/// 내장 사전 설정(FilmCraft와 같은 이름과 값). 유형마다 "(기본값)"이 맨 앞이다.
pub fn builtin_presets() -> Vec<SoundPreset> {
    use AudioType::*;
    let mk = |kind: AudioType, name: &str, f: &dyn Fn(&mut EssentialSound)| {
        let mut s = EssentialSound::new(kind);
        f(&mut s);
        s.preset = name.to_string();
        SoundPreset {
            name: name.to_string(),
            settings: s,
            builtin: true,
        }
    };
    vec![
        mk(Dialogue, DEFAULT_PRESET, &|_| {}),
        mk(Dialogue, tn!("균형 잡힌 음성"), &|s| {
            s.repair.rumble = Slot::at(40);
            s.clarity.dynamics = Slot::at(40);
            s.clarity.eq = Slot::at(50);
            s.clarity.eq_preset = tn!("균형 잡힌 음성").into();
        }),
        mk(Dialogue, tn!("잡음 섞인 대화 정리"), &|s| {
            s.repair.noise = Slot::at(60);
            s.repair.rumble = Slot::at(50);
            s.repair.dehum = Slot::at(50);
            s.clarity.dynamics = Slot::at(30);
        }),
        mk(Dialogue, tn!("팟캐스트 음성"), &|s| {
            s.repair.rumble = Slot::at(50);
            s.repair.deess = Slot::at(40);
            s.clarity.dynamics = Slot::at(60);
            s.clarity.eq = Slot::at(60);
            s.clarity.eq_preset = tn!("프레즌스 리프트").into();
            s.clarity.enhance = Slot::at(70);
        }),
        mk(Dialogue, tn!("울리는 목소리 건조하게"), &|s| {
            s.repair.reverb = Slot::at(60);
            s.repair.rumble = Slot::at(40);
            s.clarity.eq = Slot::at(40);
            s.clarity.eq_preset = tn!("탁한 소리 제거").into();
        }),
        mk(Dialogue, tn!("전화 통화"), &|s| {
            s.clarity.eq = Slot::at(100);
            s.clarity.eq_preset = tn!("전화").into();
            s.clarity.dynamics = Slot::at(50);
        }),
        mk(Dialogue, tn!("라디오 아나운서"), &|s| {
            s.clarity.eq = Slot::at(80);
            s.clarity.eq_preset = tn!("라디오 음성").into();
            s.clarity.dynamics = Slot::at(80);
            s.repair.deess = Slot::at(50);
        }),
        mk(Dialogue, tn!("홀 속 음성"), &|s| {
            s.creative.reverb = Slot::at(50);
            s.creative.reverb_preset = tn!("대형 홀").into();
        }),
        mk(Music, DEFAULT_PRESET, &|_| {}),
        mk(Music, tn!("대화 아래로 더킹"), &|s| {
            s.ducking.enabled = true;
        }),
        mk(Music, tn!("대화 아래로 깊게 더킹"), &|s| {
            s.ducking.enabled = true;
            s.ducking.reduce = -240;
            s.ducking.fade = 1200;
        }),
        mk(Music, tn!("음성 및 효과 아래로 더킹"), &|s| {
            s.ducking.enabled = true;
            s.ducking.against = vec![Dialogue, Sfx];
            s.ducking.reduce = -120;
        }),
        mk(Sfx, DEFAULT_PRESET, &|_| {}),
        mk(Sfx, tn!("왼쪽에서"), &|s| {
            s.pan.enabled = true;
            s.pan.value = -600;
        }),
        mk(Sfx, tn!("오른쪽에서"), &|s| {
            s.pan.enabled = true;
            s.pan.value = 600;
        }),
        mk(Sfx, tn!("방 안"), &|s| {
            s.creative.reverb = Slot::at(40);
            s.creative.reverb_preset = tn!("작은 방").into();
        }),
        mk(Sfx, tn!("먼 거리"), &|s| {
            s.creative.reverb = Slot::at(80);
            s.creative.reverb_preset = tn!("야외").into();
        }),
        mk(Ambience, DEFAULT_PRESET, &|_| {}),
        mk(Ambience, tn!("넓은 야외"), &|s| {
            s.creative.width = Slot::at(70);
        }),
        mk(Ambience, tn!("실내 룸톤"), &|s| {
            s.creative.reverb = Slot::at(30);
            s.creative.reverb_preset = tn!("따뜻한 방").into();
        }),
        mk(Ambience, tn!("대화 아래로 더킹"), &|s| {
            s.ducking.enabled = true;
        }),
    ]
}

/// `name`이 `kind`의 내장 사전 설정 이름인지(대소문자 무시).
pub fn is_builtin_name(kind: AudioType, name: &str) -> bool {
    builtin_presets()
        .iter()
        .any(|p| p.settings.kind == kind && p.name.to_lowercase() == name.trim().to_lowercase())
}

/// 사전 설정을 클립 설정에 적용한 결과. 같은 유형이던 클립은 사전 설정이 정하지 않는 것(잰 라우드니스와 그 게인, 클립
/// 볼륨, 음소거)을 지킨다.
pub fn with_preset(current: Option<&EssentialSound>, preset: &EssentialSound) -> EssentialSound {
    let mut s = preset.clone();
    if let Some(c) = current.filter(|c| c.kind == preset.kind) {
        s.loudness.measured = c.loudness.measured;
        s.loudness.target = c.loudness.target;
        s.loudness.gain = c.loudness.gain;
        s.volume = c.volume.clone();
        s.mute = c.mute;
    }
    s
}

// ------------------------------------------------------------------------------------- 편집

/// 라우드니스 자동 일치가 클립 하나에서 잰 결과(0.1 단위).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoudnessMatch {
    pub clip: ClipId,
    /// 잰 통합 음량(일치 게인 전, 0.1 LUFS).
    pub measured: i32,
    pub target: i32,
    /// 새 일치 게인(0.1 dB).
    pub gain: i32,
}

/// 더킹 키프레임 생성이 클립 하나에 쓸 것: 기준 레벨(0.1 dB)과 키프레임(원본 시각, 0.1 dB).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuckKeys {
    pub clip: ClipId,
    pub base: i32,
    pub keys: Vec<(Tick, i32)>,
}

impl Sequence {
    /// 기본 사운드가 다루는 클립: 고른 클립 가운데 잠기지 않은 오디오 트랙의 것(트랙 순서).
    pub fn essential_targets(&self, clips: &[ClipId]) -> Vec<ClipId> {
        self.audio
            .iter()
            .filter(|t| !t.locked)
            .flat_map(|t| t.clips.iter())
            .filter(|c| clips.contains(&c.id))
            .map(|c| c.id)
            .collect()
    }

    /// 대상 클립마다 설정을 `f`로 바꾸고 클립을 맞춘다. 바뀐 클립이 없으면 [`EditError::Unchanged`].
    fn update_essential(
        &mut self,
        clips: &[ClipId],
        at: SeqFrame,
        f: impl Fn(&Clip, &mut Option<EssentialSound>) -> Result<(), EditError>,
    ) -> Result<(), EditError> {
        let targets = self.essential_targets(clips);
        if targets.is_empty() {
            return Err(EditError::NothingSelected);
        }
        let rate = self.frame_rate();
        let mut changed = false;
        for id in targets {
            let clip = self.fx_target(id)?;
            let old = clip.essential.clone();
            let mut next = old.clone();
            f(clip, &mut next)?;
            if next != old {
                clip.essential = next;
                let tick = clip.key_time(at, rate);
                apply(clip, old.as_ref(), tick);
                changed = true;
            }
        }
        if changed { Ok(()) } else { Err(EditError::Unchanged) }
    }

    /// 오디오 유형을 지정한다. 이미 그 유형인 클립은 설정을 지키고, 나머지는 그 유형의 기본 설정이 된다.
    pub fn set_audio_type(&mut self, clips: &[ClipId], kind: AudioType, at: SeqFrame) -> Result<(), EditError> {
        self.update_essential(clips, at, |_, e| {
            if e.as_ref().is_none_or(|x| x.kind != kind) {
                *e = Some(EssentialSound::new(kind));
            }
            Ok(())
        })
    }

    /// 오디오 유형을 지운다: 기본 사운드 효과, 일치 게인, 클립 볼륨 오프셋을 되돌리고 팬(효과음)을 0으로, 음소거를 푼다.
    /// 더킹 키프레임은 남는다.
    pub fn clear_audio_type(&mut self, clips: &[ClipId], at: SeqFrame) -> Result<(), EditError> {
        self.update_essential(clips, at, |_, e| {
            *e = None;
            Ok(())
        })
    }

    /// 설정 하나를 대상 클립 모두에 바꾼다. 유형이 없는 클립이 있으면 거부한다.
    pub fn set_essential(&mut self, clips: &[ClipId], setting: &Setting, at: SeqFrame) -> Result<(), EditError> {
        self.update_essential(clips, at, |_, e| e.as_mut().ok_or(EditError::NoAudioType)?.set(setting))
    }

    /// 사전 설정(유형과 설정, 이름은 `preset.preset`)을 적용한다. 클립은 그 유형이 된다.
    pub fn apply_sound_preset(
        &mut self,
        clips: &[ClipId],
        preset: &EssentialSound,
        at: SeqFrame,
    ) -> Result<(), EditError> {
        self.update_essential(clips, at, |_, e| {
            *e = Some(with_preset(e.as_ref(), preset));
            Ok(())
        })
    }

    /// 사전 설정을 저장한 뒤: 그 유형인 대상 클립이 저장한 이름을 보인다.
    pub fn name_sound_preset(&mut self, clips: &[ClipId], kind: AudioType, name: &str) -> Result<(), EditError> {
        self.update_essential(clips, SeqFrame(0), |_, e| {
            if let Some(x) = e.as_mut().filter(|x| x.kind == kind) {
                x.preset = name.to_string();
            }
            Ok(())
        })
    }

    /// 라우드니스 자동 일치의 결과를 쓴다: 라우드니스를 켜고 잰 값·목표·일치 게인을 담는다(클립 게인이 그만큼 바뀐다).
    pub fn match_loudness(&mut self, matches: &[LoudnessMatch], at: SeqFrame) -> Result<(), EditError> {
        if matches.is_empty() {
            return Err(EditError::NothingToMatch);
        }
        let clips: Vec<ClipId> = matches.iter().map(|m| m.clip).collect();
        self.update_essential(&clips, at, |clip, e| {
            if let (Some(st), Some(m)) = (e.as_mut(), matches.iter().find(|m| m.clip == clip.id)) {
                st.loudness = Loudness {
                    enabled: true,
                    measured: Some(m.measured),
                    target: Some(m.target),
                    gain: m.gain.clamp(GAIN_RANGE.0, GAIN_RANGE.1),
                };
            }
            Ok(())
        })
    }

    /// 더킹 키프레임을 쓴다: 더킹을 켜고, 볼륨 키프레임을 모두(사용자의 것도) 지운 뒤 고정 값을 기준 레벨로 두고 새
    /// 키프레임을 넣는다. 다시 만들면 쌓이지 않고 바뀐다.
    pub fn write_ducking(&mut self, plans: &[DuckKeys]) -> Result<(), EditError> {
        if plans.is_empty() {
            return Err(EditError::NotDucked);
        }
        for plan in plans {
            let clip = self.fx_target(plan.clip)?;
            if let Some(e) = clip.essential.as_mut() {
                e.ducking.enabled = true;
            }
            let keys = &mut clip.keyframes.volume;
            keys.clear();
            clip.effects.volume = plan.base.clamp(VOLUME_RANGE.0, VOLUME_RANGE.1);
            for (at, value) in &plan.keys {
                put_key(keys, *at, (*value).clamp(VOLUME_RANGE.0, VOLUME_RANGE.1));
            }
        }
        Ok(())
    }
}

// ------------------------------------------------------------------------------------- 분석

/// 클립 자신의 소리(클립 게인과 클립 효과만)를 재는 시퀀스: `keep`의 오디오 클립만 남기고, 볼륨·채널 볼륨·패너와 그
/// 키프레임, 전환, 음소거, 트랙과 믹스의 믹서를 뺀다(FilmCraft `clip_signal`).
fn signal_sequence(sequence: &Sequence, keep: &[ClipId]) -> Sequence {
    let mut s = sequence.clone();
    for track in &mut s.video {
        track.clips.clear();
        track.transitions.clear();
    }
    for track in &mut s.audio {
        track.clips.retain(|c| keep.contains(&c.id));
        track.transitions.clear();
        track.enabled = true;
        track.muted = false;
        track.solo = false;
        track.volume = 0;
        track.pan = 0;
        track.channels = TrackChannels::Stereo;
        track.lanes = Default::default();
        for clip in &mut track.clips {
            clip.disabled = false;
            clip.essential = None;
            clip.effects = Effects {
                gain: clip.effects.gain,
                ..Effects::default()
            };
            for p in Property::ALL.into_iter().filter(|p| p.is_audio()) {
                clip.keyframes.of_mut(p).clear();
            }
        }
    }
    s.mix = MixStrip::default();
    s
}

/// 라우드니스 자동 일치로 잴 클립 하나.
#[derive(Clone, Debug)]
pub struct LoudnessProbe {
    pub clip: ClipId,
    /// 클립 자신의 소리를 클립 구간만큼(0부터) 그리는 계획.
    pub plan: RenderPlan,
    /// 한 채널로 잰다(모노 원본이나 채널 하나를 고른 클립, BS.1770과 FFmpeg `ebur128`처럼).
    pub mono: bool,
    /// 목표(0.1 LUFS).
    pub target: i32,
    /// 지금 클립 게인에 들어 있는 일치 게인(0.1 dB).
    current: i32,
}

impl LoudnessProbe {
    /// 잰 통합 음량(LUFS, 지금 일치 게인 포함)으로 이 클립의 일치. 소리가 없으면(−∞) `None`.
    pub fn result(&self, lufs: f64) -> Option<LoudnessMatch> {
        if !lufs.is_finite() {
            return None;
        }
        let measured = lufs - f64::from(self.current) / 10.0;
        let gain = f64::from(self.target) / 10.0 - measured;
        Some(LoudnessMatch {
            clip: self.clip,
            measured: (measured * 10.0).round() as i32,
            target: self.target,
            gain: ((gain * 10.0).round() as i32).clamp(GAIN_RANGE.0, GAIN_RANGE.1),
        })
    }
}

/// 더킹 분석의 한 칸(초)과 이동 평균의 칸 수.
pub const DUCK_HOP_S: f64 = 0.01;
const DUCK_WINDOW_HOPS: usize = 5;
/// 이보다 짧은 트리거는 무시하고, 이보다 짧은 틈은 잇는다(초).
const DUCK_MIN_ON_S: f64 = 0.1;
const DUCK_BRIDGE_S: f64 = 0.25;
/// 무음의 레벨(dBFS).
pub const FLOOR_DB: f32 = -120.0;

/// 더킹할 클립 하나와 그 트리거 소리.
#[derive(Clone, Debug)]
pub struct DuckProbe {
    pub clip: ClipId,
    /// 트리거 클립들을 더한 소리를 더킹되는 클립 구간만큼(0부터) 그리는 계획. 트리거가 없으면 `None`.
    pub plan: Option<RenderPlan>,
    /// 구간의 표본 수(시퀀스 샘플 레이트).
    pub samples: i64,
    pub sample_rate: u32,
    target: Clip,
    rate: FrameRate,
    ducking: Ducking,
    base: i32,
}

impl DuckProbe {
    /// 트리거 소리의 포락선([`Envelope`])으로 만든 키프레임.
    pub fn keys(&self, envelope: &[f32]) -> DuckKeys {
        let seconds = duck_seconds(
            envelope,
            self.samples as f64 / f64::from(self.sample_rate.max(1)),
            &self.ducking,
            f64::from(self.base) / 10.0,
        );
        let clip = &self.target;
        let len = self.rate.frame_to_tick(clip.end().0).0 - self.rate.frame_to_tick(clip.start.0).0;
        let keys = seconds
            .into_iter()
            .map(|(t, v)| {
                let offset = ((t * TICKS_PER_SECOND as f64).round() as i64).clamp(0, (len - 1).max(0));
                (source_tick(clip, offset, self.rate), (v * 10.0).round() as i32)
            })
            .collect();
        DuckKeys {
            clip: self.clip,
            base: self.base,
            keys,
        }
    }
}

/// 클립 시작에서 `offset`틱 뒤(시퀀스 시간)에 보이는 원본 시각(속도·역방향·프레임 고정을 따른다).
fn source_tick(clip: &Clip, offset: i64, rate: FrameRate) -> Tick {
    if let Some(hold) = clip.pace.hold {
        return hold;
    }
    let scaled = clip.pace.scale(Tick(offset)).0;
    if clip.pace.reverse {
        Tick(clip.source_out(rate).0 - scaled)
    } else {
        Tick(clip.source_in.0 + scaled)
    }
}

/// 포락선(10 ms 칸의 dBFS)에서 더킹 키프레임(클립 시작부터의 초, dB): 감도의 임계값 위의 구간을 찾아 그 아래로 줄인다.
pub fn duck_seconds(envelope: &[f32], length_s: f64, ducking: &Ducking, base_db: f64) -> Vec<(f64, f64)> {
    let threshold = sensitivity_threshold_db(f64::from(ducking.sensitivity) / 10.0);
    let regions = activity(envelope, DUCK_HOP_S, threshold, DUCK_MIN_ON_S, DUCK_BRIDGE_S);
    duck_keyframes(
        &regions,
        0.0,
        length_s,
        base_db,
        f64::from(ducking.reduce) / 10.0,
        f64::from(ducking.fade) / 1000.0,
    )
}

impl Project {
    /// 라우드니스 자동 일치로 잴 클립들: 고른 클립 가운데 유형이 있는 오디오 클립(중첩 시퀀스·그래픽은 뺀다). `target`이
    /// 있으면 유형의 목표 대신 쓴다(0.1 LUFS, −60–0 LUFS).
    pub fn loudness_probes(&self, clips: &[ClipId], target: Option<i32>) -> Vec<LoudnessProbe> {
        let Some(seq) = self.sequence() else {
            return Vec::new();
        };
        seq.essential_targets(clips)
            .into_iter()
            .filter_map(|id| {
                let (_, clip) = seq.clip(id)?;
                let st = clip.essential.as_ref()?;
                let asset = self.asset(clip.asset)?;
                if clip.graphic.is_some() || matches!(asset.info.kind, MediaKind::Sequence | MediaKind::Graphic) {
                    return None;
                }
                let channels = asset.info.audio.as_ref()?.channels;
                let plan = self.signal_plan(seq, &[id], clip.start, clip.end()).ok()?;
                Some(LoudnessProbe {
                    clip: id,
                    plan,
                    mono: clip.channels.len() == 1 || (clip.channels.is_empty() && channels == 1),
                    target: target.unwrap_or(st.kind.loudness_target()).clamp(-600, 0),
                    current: st.loudness_gain(),
                })
            })
            .collect()
    }

    /// 더킹할 클립들(고른 음악·앰비언스 클립)과 그 트리거: 다른 오디오 트랙에서 겹치고 쓰는(사용을 끄지 않은) 클립
    /// 가운데 음소거하지 않은 `against` 유형의 클립, "태그 없음"이면 유형이 없는 클립도. 트랙 음소거·솔로는 보지 않는다.
    pub fn duck_probes(&self, clips: &[ClipId]) -> Result<Vec<DuckProbe>, EditError> {
        let seq = self.sequence().ok_or(EditError::NoSequence)?;
        let rate = seq.frame_rate();
        let all: Vec<&Clip> = seq.audio.iter().flat_map(|t| t.clips.iter()).collect();
        let mut out = Vec::new();
        for id in seq.essential_targets(clips) {
            let Some((_, clip)) = seq.clip(id) else { continue };
            let Some(st) = clip.essential.as_ref().filter(|e| e.kind.has(Section::Ducking)) else {
                continue;
            };
            let d = &st.ducking;
            let triggers: Vec<ClipId> = all
                .iter()
                .filter(|o| o.id != id && !o.disabled && o.start < clip.end() && clip.start < o.end())
                .filter(|o| match &o.essential {
                    Some(e) => !e.mute && d.against.contains(&e.kind),
                    None => d.against_untyped,
                })
                .map(|o| o.id)
                .collect();
            let plan = if triggers.is_empty() {
                None
            } else {
                self.signal_plan(seq, &triggers, clip.start, clip.end()).ok()
            };
            // 볼륨에 키프레임이 있으면 그 가장 큰 값, 아니면 고정 값.
            let base = clip
                .keyframes
                .volume
                .iter()
                .map(|k| k.value.0)
                .max()
                .unwrap_or(clip.effects.volume);
            let sample_rate = seq.sample_rate();
            out.push(DuckProbe {
                clip: id,
                plan,
                samples: rate.sample_at_frame(clip.end().0, sample_rate)
                    - rate.sample_at_frame(clip.start.0, sample_rate),
                sample_rate,
                target: clip.clone(),
                rate,
                ducking: d.clone(),
                base,
            });
        }
        if out.is_empty() {
            return Err(EditError::NotDucked);
        }
        Ok(out)
    }

    /// `keep` 클립 자신의 소리를 `[start, end)`만큼 그리는 계획.
    fn signal_plan(
        &self,
        sequence: &Sequence,
        keep: &[ClipId],
        start: SeqFrame,
        end: SeqFrame,
    ) -> Result<RenderPlan, RenderError> {
        Ok(self.plan_of(&signal_sequence(sequence, keep))?.slice(start, end))
    }
}

/// 트리거 소리의 포락선을 재는 것(FilmCraft `trigger_envelope`): 10 ms 칸마다 0.5·(L² + R²)의 평균 전력, 가운데에 놓인
/// 다섯 칸의 이동 평균, dBFS(−120 아래는 −120).
#[derive(Clone, Debug)]
pub struct Envelope {
    hop: usize,
    filled: usize,
    sum: f64,
    power: Vec<f64>,
}

impl Envelope {
    pub fn new(sample_rate: u32) -> Self {
        Envelope {
            hop: ((f64::from(sample_rate) * DUCK_HOP_S).round() as usize).max(1),
            filled: 0,
            sum: 0.0,
            power: Vec::new(),
        }
    }

    /// 스테레오 인터리브 표본을 더한다.
    pub fn push(&mut self, stereo: &[f32]) {
        for frame in stereo.as_chunks::<2>().0 {
            let (l, r) = (f64::from(frame[0]), f64::from(frame[1]));
            self.sum += 0.5 * (l * l + r * r);
            self.filled += 1;
            if self.filled == self.hop {
                self.power.push(self.sum / self.hop as f64);
                self.sum = 0.0;
                self.filled = 0;
            }
        }
    }

    /// `samples`표본 구간의 포락선(칸 수는 올림). 모자라는 끝은 무음이다.
    pub fn finish(mut self, samples: i64) -> Vec<f32> {
        if self.filled > 0 {
            self.power.push(self.sum / self.filled as f64);
        }
        let hops = (samples.max(0) as usize).div_ceil(self.hop);
        self.power.resize(hops, 0.0);
        let h = DUCK_WINDOW_HOPS / 2;
        (0..hops)
            .map(|k| {
                let (lo, hi) = (k.saturating_sub(h), (k + h + 1).min(hops));
                let mean = self.power[lo..hi].iter().sum::<f64>() / (hi - lo) as f64;
                ((10.0 * mean.max(1e-12).log10()) as f32).max(FLOOR_DB)
            })
            .collect()
    }
}

/// 포락선이 `threshold_db`를 넘는 구간(초). 먼저 `bridge_s`보다 짧은 틈을 잇고, 그 뒤 `min_on_s`보다 짧은 구간을 뺀다.
/// 칸 `k`는 `[k·hop, (k+1)·hop)`이다.
pub fn activity(env_db: &[f32], hop_s: f64, threshold_db: f64, min_on_s: f64, bridge_s: f64) -> Vec<(f64, f64)> {
    let mut raw: Vec<(f64, f64)> = Vec::new();
    let mut start: Option<usize> = None;
    for (k, &v) in env_db.iter().enumerate() {
        match (f64::from(v) > threshold_db, start) {
            (true, None) => start = Some(k),
            (false, Some(s)) => {
                raw.push((s as f64 * hop_s, k as f64 * hop_s));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        raw.push((s as f64 * hop_s, env_db.len() as f64 * hop_s));
    }
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for r in raw {
        match merged.last_mut() {
            Some(last) if r.0 - last.1 < bridge_s - 1e-9 => last.1 = r.1,
            _ => merged.push(r),
        }
    }
    merged.retain(|(a, b)| b - a >= min_on_s - 1e-9);
    merged
}

/// 더킹의 감도(0–10)를 검출 임계값(dBFS)으로: −20 − 4·감도(0 → −20, 6 → −44, 10 → −60).
pub fn sensitivity_threshold_db(sensitivity: f64) -> f64 {
    -20.0 - 4.0 * sensitivity.clamp(0.0, 10.0)
}

/// 구간마다 볼륨을 `reduce_db`만큼 줄이는 키프레임 (초, dB): `a − fade`의 기준에서 `a`의 줄인 값으로 내려가 `b`까지
/// 머물고 `b + fade`에 기준으로 돌아온다. 경사가 겹치는(틈이 2·fade 이하인) 구간은 합쳐 줄인 채로 둔다.
/// `[clip_start_s, clip_end_s]` 밖은 자르고, 클립 끝에 잘린 경사는 그 자리의 값을 갖는다. 시각은 늘 커지고, 구간이
/// 없으면 키프레임도 없다. 페이드는 1 ms보다 짧지 않다.
pub fn duck_keyframes(
    regions: &[(f64, f64)],
    clip_start_s: f64,
    clip_end_s: f64,
    base_db: f64,
    reduce_db: f64,
    fade_s: f64,
) -> Vec<(f64, f64)> {
    let fade = fade_s.max(1e-3);
    let ducked = base_db - reduce_db.abs();
    let mut sorted: Vec<(f64, f64)> = regions
        .iter()
        .copied()
        .filter(|(a, b)| b > a && *b > clip_start_s && *a < clip_end_s)
        .collect();
    sorted.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut groups: Vec<(f64, f64)> = Vec::new();
    for r in sorted {
        match groups.last_mut() {
            Some(g) if r.0 - fade <= g.1 + fade => g.1 = g.1.max(r.1),
            _ => groups.push(r),
        }
    }
    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut push = |t: f64, v: f64| {
        if t < clip_start_s || t > clip_end_s {
            return;
        }
        match out.last_mut() {
            Some(last) if t <= last.0 + 1e-9 => last.1 = v,
            _ => out.push((t, v)),
        }
    };
    let down = |a: f64, t: f64| base_db + (ducked - base_db) * ((t - (a - fade)) / fade).clamp(0.0, 1.0);
    let up = |b: f64, t: f64| ducked + (base_db - ducked) * ((t - b) / fade).clamp(0.0, 1.0);
    for (a, b) in groups {
        let ramp_start = a - fade;
        if ramp_start >= clip_start_s {
            push(ramp_start, base_db);
        } else {
            push(clip_start_s, down(a, clip_start_s));
        }
        push(a.max(clip_start_s), ducked);
        if b < clip_end_s {
            push(b, ducked);
            if b + fade <= clip_end_s {
                push(b + fade, base_db);
            } else {
                push(clip_end_s, up(b, clip_end_s));
            }
        } else {
            push(clip_end_s, ducked);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strictly_increasing(k: &[(f64, f64)]) -> bool {
        k.windows(2).all(|w| w[1].0 > w[0].0)
    }

    #[test]
    fn settings_are_validated_clamped_and_clear_the_preset() {
        let mut s = EssentialSound::new(AudioType::Dialogue);
        assert_eq!(s.preset, DEFAULT_PRESET);
        s.set(&Setting::SlotOn(SlotId::Noise, true)).unwrap();
        s.set(&Setting::Amount(SlotId::Noise, 420)).unwrap();
        assert_eq!(s.repair.noise, Slot { on: true, amount: 100 });
        s.set(&Setting::EqPreset("전화".into())).unwrap();
        assert_eq!(s.clarity.eq_preset, "전화");
        assert_eq!(s.set(&Setting::EqPreset("없음".into())), Err(EditError::UnknownPreset));
        assert_eq!(
            s.set(&Setting::ReverbPreset("없음".into())),
            Err(EditError::UnknownPreset)
        );
        assert!(s.preset.is_empty(), "a manual change leaves the preset");
        s.set(&Setting::DuckAgainst(vec![
            AudioType::Dialogue,
            AudioType::Sfx,
            AudioType::Dialogue,
        ]))
        .unwrap();
        assert_eq!(s.ducking.against, [AudioType::Dialogue, AudioType::Sfx]);
        // 범위.
        s.set(&Setting::HumHz(54)).unwrap();
        assert_eq!(s.repair.hum_hz, 50);
        s.set(&Setting::HumHz(55)).unwrap();
        assert_eq!(s.repair.hum_hz, 60);
        s.set(&Setting::Reduce(-999)).unwrap();
        s.set(&Setting::Fade(9000)).unwrap();
        s.set(&Setting::Sensitivity(-3)).unwrap();
        s.set(&Setting::Pan(5000)).unwrap();
        s.set(&Setting::VolumeLevel(400)).unwrap();
        assert_eq!(
            (
                s.ducking.reduce,
                s.ducking.fade,
                s.ducking.sensitivity,
                s.pan.value,
                s.volume.level
            ),
            (-400, 5000, 0, 1000, 150)
        );
        // 클립 볼륨과 음소거는 사전 설정 이름을 지우지 않는다.
        s.preset = "팟캐스트 음성".into();
        s.set(&Setting::VolumeOn(true)).unwrap();
        s.set(&Setting::Mute(true)).unwrap();
        assert_eq!(s.preset, "팟캐스트 음성");
        assert_eq!(
            s.set(&Setting::Section(Section::Duration, true)),
            Err(EditError::Unchanged)
        );
    }

    #[test]
    fn effects_follow_the_filmcraft_formulas() {
        let mut s = EssentialSound::new(AudioType::Dialogue);
        for id in [
            SlotId::Noise,
            SlotId::Rumble,
            SlotId::DeHum,
            SlotId::DeEss,
            SlotId::Dynamics,
        ] {
            s.set(&Setting::SlotOn(id, true)).unwrap();
        }
        s.set(&Setting::SlotOn(SlotId::Eq, true)).unwrap();
        s.set(&Setting::EqPreset("전화".into())).unwrap();
        s.set(&Setting::SlotOn(SlotId::Enhance, true)).unwrap();
        s.set(&Setting::SlotOn(SlotId::Reverb, true)).unwrap();
        s.set(&Setting::SlotOn(SlotId::DeReverb, true)).unwrap();
        let fx = s.effects();
        let kinds: Vec<FxKind> = fx.iter().map(|f| f.kind).collect();
        // 잔향 감소는 효과가 없다.
        assert_eq!(
            kinds,
            [
                FxKind::Highpass,
                FxKind::DeNoise,
                FxKind::DeHummer,
                FxKind::DeEsser,
                FxKind::DynamicsProcessing,
                FxKind::ParametricEq,
                FxKind::EnhanceSpeech,
                FxKind::StudioReverb
            ]
        );
        assert!(fx.iter().all(|f| f.essential && f.enabled));
        let of = |k: FxKind| fx.iter().find(|f| f.kind == k).unwrap();
        // 양 5: 하이패스 90 Hz, 노이즈 50 %, 험 −40 dB(60 Hz), 디에서 −12 dB / 12 dB, 다이내믹 −24 dB 3.75:1.
        assert_eq!(of(FxKind::Highpass).real(0), 90.0);
        assert_eq!(of(FxKind::DeNoise).real(0), 50.0);
        assert_eq!(
            (of(FxKind::DeHummer).value(0), of(FxKind::DeHummer).real(1)),
            (1, -40.0)
        );
        assert_eq!(
            (of(FxKind::DeEsser).real(1), of(FxKind::DeEsser).real(2)),
            (-12.0, 12.0)
        );
        let dynamics = of(FxKind::DynamicsProcessing);
        assert_eq!(
            (dynamics.real(0), dynamics.value(1), dynamics.real(2), dynamics.real(3)),
            (-24.0, 38, 5.0, 120.0)
        );
        // 전화 EQ의 절반: 로우 셸프 400 Hz −9 dB, 밴드 3 1500 Hz +3 dB Q 0.7, 하이 셸프 3500 Hz −9 dB.
        let eq = of(FxKind::ParametricEq);
        assert_eq!((eq.real(5), eq.real(6)), (400.0, -9.0));
        assert_eq!((eq.real(17), eq.real(18), eq.real(19)), (1500.0, 3.0, 0.7));
        assert_eq!((eq.real(29), eq.real(30)), (3500.0, -9.0));
        // 음성 향상: 양 10 → 믹스 100 %, 저음.
        assert_eq!(
            (of(FxKind::EnhanceSpeech).real(0), of(FxKind::EnhanceSpeech).value(1)),
            (100.0, 0)
        );
        // 잔향: 작은 방, 웻 40 %(양 5에서 FilmCraft의 믹스 28.6 %).
        let reverb = of(FxKind::StudioReverb);
        assert_eq!(
            (
                reverb.real(0),
                reverb.real(1),
                reverb.real(2),
                reverb.real(3),
                reverb.real(4)
            ),
            (25.0, 25.0, 60.0, 100.0, 40.0)
        );
        // 스테레오 폭은 앰비언스만(양 7 → 170 %).
        let mut a = EssentialSound::new(AudioType::Ambience);
        a.set(&Setting::SlotOn(SlotId::Width, true)).unwrap();
        a.set(&Setting::Amount(SlotId::Width, 70)).unwrap();
        assert_eq!(a.effects()[0].kind, FxKind::StereoWidth);
        assert_eq!(a.effects()[0].real(0), 170.0);
        let mut sfx = EssentialSound::new(AudioType::Sfx);
        sfx.creative.width = Slot::at(70);
        assert!(sfx.effects().is_empty());
        // 구역을 끄면 효과는 남고 꺼진다.
        s.set(&Setting::Section(Section::Repair, false)).unwrap();
        assert!(!s.effects()[0].enabled && s.effects()[5].enabled);
    }

    #[test]
    fn presets_are_valid_and_unique() {
        let ps = builtin_presets();
        for t in AudioType::ALL {
            let mine: Vec<_> = ps.iter().filter(|p| p.settings.kind == t).collect();
            assert_eq!(mine[0].name, DEFAULT_PRESET);
            let mut names: Vec<_> = mine.iter().map(|p| p.name.as_str()).collect();
            names.sort();
            names.dedup();
            assert_eq!(names.len(), mine.len());
        }
        for p in &ps {
            assert!(eq_preset(&p.settings.clarity.eq_preset).is_some());
            assert!(reverb_preset(&p.settings.creative.reverb_preset).is_some());
            assert_eq!(p.settings.preset, p.name);
        }
        assert!(is_builtin_name(AudioType::Music, "대화 아래로 깊게 더킹"));
        assert!(!is_builtin_name(AudioType::Dialogue, "대화 아래로 깊게 더킹"));
        // 저장한 값이 그대로 돌아온다.
        let s = &ps[3].settings;
        let back: EssentialSound = serde_json::from_str(&serde_json::to_string(s).unwrap()).unwrap();
        assert_eq!(&back, s);
        // 사전 설정은 같은 유형의 잰 라우드니스·클립 볼륨·음소거를 지킨다.
        let mut current = EssentialSound::new(AudioType::Dialogue);
        current.loudness.gain = -35;
        current.volume = ClipVolume { on: true, level: -30 };
        current.mute = true;
        let applied = with_preset(Some(&current), &ps[3].settings);
        assert_eq!(
            (applied.loudness.gain, applied.volume.level, applied.mute),
            (-35, -30, true)
        );
        assert_eq!(applied.preset, "팟캐스트 음성");
        let other = with_preset(Some(&EssentialSound::new(AudioType::Music)), &ps[3].settings);
        assert_eq!(other.loudness.gain, 0);
        // 사전 설정으로 저장하면 라우드니스·클립 볼륨·음소거를 담지 않는다.
        let saved = current.for_preset("내 목소리");
        assert_eq!((saved.loudness.gain, saved.volume.on, saved.mute), (0, false, false));
        assert_eq!(saved.preset, "내 목소리");
    }

    #[test]
    fn activity_bridges_then_drops_blips() {
        let hop = 0.01;
        let mut env = vec![-80.0f32; 300];
        // 0.50–1.00과 1.10–1.50(틈 0.1초는 잇는다), 2.00–2.03의 짧은 소리(뺀다).
        for (a, b) in [(50, 100), (110, 150), (200, 203)] {
            env[a..b].iter_mut().for_each(|v| *v = -20.0);
        }
        let r = activity(&env, hop, -40.0, 0.1, 0.2);
        assert_eq!(r.len(), 1);
        assert!((r[0].0 - 0.5).abs() < 1e-6 && (r[0].1 - 1.5).abs() < 1e-6, "{r:?}");
        assert_eq!(activity(&env, hop, -40.0, 0.1, 0.0).len(), 2);
        let mut env2 = vec![-80.0f32; 10];
        env2[5..].iter_mut().for_each(|v| *v = 0.0);
        assert_eq!(activity(&env2, 0.1, -40.0, 0.0, 0.0), vec![(0.5, 1.0)]);
    }

    #[test]
    fn sensitivity_mapping() {
        assert_eq!(sensitivity_threshold_db(5.0), -40.0);
        assert_eq!(sensitivity_threshold_db(0.0), -20.0);
        assert_eq!(sensitivity_threshold_db(6.0), -44.0);
        assert_eq!(sensitivity_threshold_db(10.0), -60.0);
        assert_eq!(sensitivity_threshold_db(99.0), -60.0);
    }

    #[test]
    fn duck_keyframes_basic_merge_and_clamp() {
        let k = duck_keyframes(&[(2.0, 4.0)], 0.0, 10.0, 0.0, 15.0, 0.5);
        assert_eq!(k, vec![(1.5, 0.0), (2.0, -15.0), (4.0, -15.0), (4.5, 0.0)]);
        // 경사가 겹친다(4.5 > 4.8 − 0.5): 줄인 채로 둔다.
        let k = duck_keyframes(&[(2.0, 4.0), (4.8, 6.0)], 0.0, 10.0, -3.0, 12.0, 0.5);
        assert_eq!(k, vec![(1.5, -3.0), (2.0, -15.0), (6.0, -15.0), (6.5, -3.0)]);
        let k = duck_keyframes(&[(5.0, 6.0), (1.0, 2.0)], 0.0, 10.0, 0.0, 10.0, 0.25);
        assert_eq!(k.len(), 8);
        assert!(strictly_increasing(&k));
        assert!(duck_keyframes(&[], 0.0, 10.0, 0.0, 10.0, 0.5).is_empty());
        // 클립 앞에서 시작하는 구간은 시작에서 다 줄어 있다.
        assert_eq!(
            duck_keyframes(&[(-1.0, 2.0)], 0.0, 10.0, 0.0, 10.0, 0.5),
            vec![(0.0, -10.0), (2.0, -10.0), (2.5, 0.0)]
        );
        let k = duck_keyframes(&[(0.25, 2.0)], 0.0, 10.0, 0.0, 10.0, 0.5);
        assert_eq!((k[0], k[1]), ((0.0, -5.0), (0.25, -10.0)));
        assert_eq!(
            duck_keyframes(&[(8.0, 12.0)], 0.0, 10.0, 0.0, 10.0, 0.5),
            vec![(7.5, 0.0), (8.0, -10.0), (10.0, -10.0)]
        );
        let k = duck_keyframes(&[(8.0, 9.75)], 0.0, 10.0, 0.0, 10.0, 0.5);
        assert_eq!(*k.last().unwrap(), (10.0, -5.0));
        assert!(duck_keyframes(&[(11.0, 12.0)], 0.0, 10.0, 0.0, 10.0, 0.5).is_empty());
        let k = duck_keyframes(&[(2.0, 3.0)], 0.0, 10.0, 0.0, 10.0, 0.0);
        assert!(strictly_increasing(&k) && k.len() == 4);
    }

    /// FilmCraft `essential_sound_tests.rs`의 더킹 벡터: 대화가 [2, 4]초와 [6, 7.5]초, −15 dB, 0.8초.
    #[test]
    fn ducking_vector_from_filmcraft() {
        let want = [
            (1.2, 0.0),
            (2.0, -15.0),
            (4.0, -15.0),
            (4.8, 0.0),
            (5.2, 0.0),
            (6.0, -15.0),
            (7.5, -15.0),
            (8.3, 0.0),
        ];
        // 구간에서 바로.
        let k = duck_keyframes(&[(2.0, 4.0), (6.0, 7.5)], 0.0, 10.0, 0.0, -15.0, 0.8);
        assert_eq!(k.len(), want.len());
        for ((t, v), (wt, wv)) in k.iter().zip(want) {
            assert!((t - wt).abs() < 1e-9 && (v - wv).abs() < 1e-9, "{k:?}");
        }
        // 48 kHz 표본에서: 말소리 대신 220 Hz(−9 dBFS)를 [2, 4]·[6, 7.5]초에 두고 포락선부터.
        let sr = 48_000u32;
        let n = 10 * sr as usize;
        let mut env = Envelope::new(sr);
        let samples: Vec<f32> = (0..n)
            .flat_map(|i| {
                let t = i as f64 / f64::from(sr);
                let on = (2.0..4.0).contains(&t) || (6.0..7.5).contains(&t);
                let v = if on {
                    (0.5 * (std::f64::consts::TAU * 220.0 * t).sin()) as f32
                } else {
                    0.0
                };
                [v, v]
            })
            .collect();
        for chunk in samples.chunks(4096) {
            env.push(chunk);
        }
        let env = env.finish(n as i64);
        assert_eq!(env.len(), 1000);
        let ducking = Ducking {
            enabled: true,
            ..Ducking::default()
        };
        let k = duck_seconds(&env, 10.0, &ducking, 0.0);
        assert_eq!(k.len(), want.len(), "{k:?}");
        for ((t, v), (wt, wv)) in k.iter().zip(want) {
            assert!((t - wt).abs() <= 0.06, "keyframe at {t} s, expected {wt} s");
            assert!((v - wv).abs() < 1e-9);
        }
        // 트리거가 없으면 키프레임이 없다(기준 레벨로 평평하다).
        assert!(duck_seconds(&Envelope::new(sr).finish(n as i64), 10.0, &ducking, 0.0).is_empty());
    }

    #[test]
    fn envelope_levels() {
        // 1초 무음, 1초 ±0.1 사각파(−20 dBFS).
        let sr = 1000;
        let x: Vec<f32> = (0..2000)
            .flat_map(|i| {
                let v = if i < 1000 {
                    0.0
                } else if i % 2 == 0 {
                    0.1
                } else {
                    -0.1
                };
                [v, v]
            })
            .collect();
        let mut env = Envelope::new(sr);
        env.push(&x);
        let e = env.finish(2000);
        assert_eq!(e.len(), 200);
        assert_eq!(e[10], FLOOR_DB);
        assert!((e[150] + 20.0).abs() < 0.01, "{}", e[150]);
        assert!(e[100] < -20.0 && e[100] > -30.0);
    }
}
