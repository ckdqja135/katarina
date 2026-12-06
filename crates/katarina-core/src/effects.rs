//! 클립의 고정 효과: 모션(위치·비율·회전), 불투명도, 볼륨(FilmCraft·프리미어의 효과 컨트롤 맨 위
//! 효과들, `crates/project/src/effect.rs`).
//!
//! 값은 0.1 단위의 정수로 둔다. 정확히 같은지 비교할 수 있어 렌더 계획이 같은 효과의 구간을 합치고,
//! 저장한 값이 그대로 돌아온다. 비율 100%는 지금처럼 화면에 맞춘 크기다(FilmCraft의 "프레임 크기로
//! 비율 조정"을 켠 것과 같다).

use serde::{Deserialize, Serialize};

use crate::edit::EditError;
use crate::model::ClipId;
use crate::timeline::Sequence;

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

impl Sequence {
    /// 클립의 고정 효과를 바꾼다. 범위 밖의 값은 범위 안으로 맞춘다. 잠긴 트랙은 바꾸지 않는다.
    pub fn set_effects(&mut self, clip: ClipId, effects: Effects) -> Result<(), EditError> {
        let track = self.clip(clip).ok_or(EditError::ClipNotFound(clip))?.0.id;
        self.unlocked(track)?;
        let effects = effects.clamped();
        let target = self
            .track_mut(track)
            .and_then(|t| t.clip_mut(clip))
            .ok_or(EditError::ClipNotFound(clip))?;
        if target.effects == effects {
            return Err(EditError::Unchanged);
        }
        target.effects = effects;
        Ok(())
    }
}
