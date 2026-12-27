//! 마스크(FilmCraft `crates/project/src/mask.rs`, `crates/engine/src/masks.rs`): 타원, 4점 다각형(둥근 사각형),
//! 펜으로 그린 베지어. 불투명도의 마스크는 클립을 오려 낸다.
//!
//! 마스크는 닫힌 3차 베지어 경로다. 꼭짓점마다 들어오고 나가는 접선이 있고(꼭짓점에 대한 상대 위치, 0이면
//! 모서리), 꼭짓점 i에서 i+1로 가는 조각은 `p_i, p_i+out_i, p_{i+1}+in_{i+1}, p_{i+1}`이다. 좌표는 **클립
//! 픽셀**(원본의 보이는 크기: 회전·픽셀 비율을 반영한 것, 모션 전)의 1/100 단위 정수다. 같은지 비교·해시할 수
//! 있고, 추적이 프레임마다 조금씩 옮겨도 반올림이 쌓이지 않는다. 페더·불투명도·확장은 다른 효과처럼 0.1 단위다.
//!
//! - **마스크 패스**는 꼭짓점 수가 같은 키프레임 사이를 꼭짓점·접선마다 보간하고, 수가 다르면 다음 키프레임까지
//!   앞 경로를 그대로 둔다.
//! - **모드**: 마스크를 위에서 아래로 합친다. 첫 활성 마스크의 모드가 시작 값을 정한다(빼기·교차·어둡게 하기는
//!   화면 전체에서, 나머지는 빈 곳에서). 없음은 건너뛴다.
//! - 키프레임 시각은 다른 효과처럼 원본 시각이다. 재생 헤드에서 바꾼 값은 시계가 켜져 있으면 그 자리의
//!   키프레임이 된다. 꼭짓점을 지우거나 모서리를 둥글게 하면 모든 키프레임에 같이 한다.

use katarina_i18n::{t, tc, tf};
use serde::{Deserialize, Serialize};

use crate::edit::EditError;
use crate::effects::Keyframe;
use crate::keyframe::{DEFAULT_INFLUENCE, Interp, ease};
use crate::model::ClipId;
use crate::time::{SeqFrame, Tick};
use crate::timeline::{Sequence, TrackKind};

/// 사분원을 3차 베지어로 그릴 때 접선 길이(반지름에 대한 비).
pub const KAPPA: f64 = 0.552_284_749_830_793_4;

/// 클립 픽셀의 1/100 단위 점.
pub type Point = (i32, i32);

fn to_px(v: Point) -> (f64, f64) {
    (f64::from(v.0) / 100.0, f64::from(v.1) / 100.0)
}

fn from_px((x, y): (f64, f64)) -> Point {
    ((x * 100.0).round() as i32, (y * 100.0).round() as i32)
}

fn is_zero(v: &Point) -> bool {
    *v == (0, 0)
}

/// 꼭짓점 하나와 그 접선(꼭짓점에 대한 상대 위치, 0이면 모서리).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MaskVertex {
    pub p: Point,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub t_in: Point,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub t_out: Point,
}

impl MaskVertex {
    /// 모서리 꼭짓점(픽셀).
    pub fn corner(p: (f64, f64)) -> Self {
        Self {
            p: from_px(p),
            ..Self::default()
        }
    }

    /// 부드러운 꼭짓점: 나가는 접선 `t`, 들어오는 접선 −`t`(픽셀).
    pub fn smooth(p: (f64, f64), t: (f64, f64)) -> Self {
        Self {
            p: from_px(p),
            t_in: from_px((-t.0, -t.1)),
            t_out: from_px(t),
        }
    }

    pub fn is_corner(&self) -> bool {
        is_zero(&self.t_in) && is_zero(&self.t_out)
    }
}

/// 닫힌 3차 베지어 경로(클립 픽셀).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MaskPath {
    pub vertices: Vec<MaskVertex>,
}

impl MaskPath {
    /// 축에 맞춘 타원: 부드러운 꼭짓점 넷(위, 오른쪽, 아래, 왼쪽).
    pub fn ellipse(center: (f64, f64), radius: (f64, f64)) -> Self {
        let ((cx, cy), (rx, ry)) = (center, radius);
        let k = KAPPA;
        Self {
            vertices: vec![
                MaskVertex::smooth((cx, cy - ry), (rx * k, 0.0)),
                MaskVertex::smooth((cx + rx, cy), (0.0, ry * k)),
                MaskVertex::smooth((cx, cy + ry), (-rx * k, 0.0)),
                MaskVertex::smooth((cx - rx, cy), (0.0, -ry * k)),
            ],
        }
    }

    /// 점들을 잇는 다각형(모서리 꼭짓점).
    pub fn polygon(points: &[(f64, f64)]) -> Self {
        Self {
            vertices: points.iter().map(|p| MaskVertex::corner(*p)).collect(),
        }
    }

    /// 축에 맞춘 사각형(4점 다각형 마스크).
    pub fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Self {
        Self::polygon(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)])
    }

    /// 모서리를 `radius`만큼 둥글린 사각형. `radius`가 0 이하이거나 수가 아니면 [`MaskPath::rect`].
    pub fn rounded_rect(x0: f64, y0: f64, x1: f64, y1: f64, radius: f64) -> Self {
        let r = Self::rect(x0, y0, x1, y1);
        if radius.is_finite() && radius > 0.0 {
            r.with_rounded_corners(radius, &[0, 1, 2, 3])
        } else {
            r
        }
    }

    pub fn len(&self) -> usize {
        self.vertices.len()
    }

    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty()
    }

    /// [`MaskPath::with_rounded_corners`]가 둥글릴 수 있는 날카로운 모서리: 두 조각이 모두 곧은 모서리 꼭짓점.
    pub fn roundable_corners(&self) -> Vec<usize> {
        let n = self.vertices.len();
        if n < 3 {
            return Vec::new();
        }
        let v = &self.vertices;
        (0..n)
            .filter(|&i| v[i].is_corner() && is_zero(&v[(i + n - 1) % n].t_out) && is_zero(&v[(i + 1) % n].t_in))
            .collect()
    }

    /// 고른 모서리마다 반지름 `radius`(픽셀)의 원호를 둔 경로: 이웃 변 위의 두 꼭짓점을 3차 원호로 잇는다(손잡이
    /// `4/3·tan(φ/4)·r`, φ는 꺾이는 각). 원호는 각 변의 반을 넘지 않게 줄인다. 둥글릴 수 있는 모서리는 늘
    /// 두 꼭짓점이 된다(곧거나 되꺾이거나 길이가 0인 변이면 같은 자리의 두 모서리). 그래서 키프레임마다 같은
    /// 목록을 쓰면 꼭짓점 수가 같게 남는다. 다른 번호(범위 밖, 곡선, 중복)는 그대로 둔다.
    pub fn with_rounded_corners(&self, radius: f64, corners: &[usize]) -> Self {
        let n = self.vertices.len();
        let roundable = self.roundable_corners();
        let round = |i: usize| corners.contains(&i) && roundable.contains(&i);
        let radius = if radius.is_finite() {
            radius.clamp(0.0, 1e7)
        } else {
            0.0
        };
        let mut vertices = Vec::with_capacity(n * 2);
        for (i, v) in self.vertices.iter().enumerate() {
            if !round(i) {
                vertices.push(*v);
                continue;
            }
            let (p, prev, next) = (
                to_px(v.p),
                to_px(self.vertices[(i + n - 1) % n].p),
                to_px(self.vertices[(i + 1) % n].p),
            );
            let (a, b) = ((p.0 - prev.0, p.1 - prev.1), (next.0 - p.0, next.1 - p.1));
            let (la, lb) = (a.0.hypot(a.1), b.0.hypot(b.1));
            let fillet = (la > 1e-9 && lb > 1e-9 && radius > 0.0)
                .then_some(((a.0 / la, a.1 / la), (b.0 / lb, b.1 / lb)))
                .and_then(|(u, w)| {
                    // 들어오는 방향과 나가는 방향 사이의 꺾이는 각 φ.
                    let phi = (u.0 * w.0 + u.1 * w.1).clamp(-1.0, 1.0).acos();
                    if !(1e-6..std::f64::consts::PI - 1e-6).contains(&phi) {
                        return None;
                    }
                    let tan_half = (phi / 2.0).tan();
                    let d = (radius * tan_half).min(la / 2.0).min(lb / 2.0);
                    let h = 4.0 / 3.0 * (phi / 4.0).tan() * (d / tan_half);
                    Some((u, w, d, h))
                });
            match fillet {
                Some((u, w, d, h)) => {
                    vertices.push(MaskVertex {
                        p: from_px((p.0 - u.0 * d, p.1 - u.1 * d)),
                        t_in: (0, 0),
                        t_out: from_px((u.0 * h, u.1 * h)),
                    });
                    vertices.push(MaskVertex {
                        p: from_px((p.0 + w.0 * d, p.1 + w.1 * d)),
                        t_in: from_px((-w.0 * h, -w.1 * h)),
                        t_out: (0, 0),
                    });
                }
                None => vertices.extend(
                    [MaskVertex {
                        p: v.p,
                        ..MaskVertex::default()
                    }; 2],
                ),
            }
        }
        Self { vertices }
    }

    /// 모든 꼭짓점을 `d`(1/100 픽셀)만큼 옮긴 경로.
    pub fn translated(&self, d: Point) -> Self {
        Self {
            vertices: self
                .vertices
                .iter()
                .map(|v| MaskVertex {
                    p: (v.p.0 + d.0, v.p.1 + d.1),
                    ..*v
                })
                .collect(),
        }
    }

    /// 다각형으로 편 것(마지막 점은 첫 점과 이어진다): 현이 곡선에서 `tol`(픽셀)보다 멀어지지 않는다. 곧은 조각은
    /// 끝점만 낸다.
    pub fn flatten(&self, tol: f64) -> Vec<(f64, f64)> {
        let n = self.vertices.len();
        let Some(first) = self.vertices.first() else {
            return Vec::new();
        };
        let mut out = vec![to_px(first.p)];
        if n < 2 {
            return out;
        }
        let tol = tol.max(1e-4);
        for i in 0..n {
            let (a, b) = (&self.vertices[i], &self.vertices[(i + 1) % n]);
            let (p0, p3) = (to_px(a.p), to_px(b.p));
            if !(is_zero(&a.t_out) && is_zero(&b.t_in)) {
                let (c1, c2) = (
                    to_px((a.p.0 + a.t_out.0, a.p.1 + a.t_out.1)),
                    to_px((b.p.0 + b.t_in.0, b.p.1 + b.t_in.1)),
                );
                // 3차 곡선의 현 수에 대한 Wang의 한계.
                let d1 = (p0.0 - 2.0 * c1.0 + c2.0).hypot(p0.1 - 2.0 * c1.1 + c2.1);
                let d2 = (c1.0 - 2.0 * c2.0 + p3.0).hypot(c1.1 - 2.0 * c2.1 + p3.1);
                let steps = ((0.75 * d1.max(d2) / tol).sqrt().ceil() as usize).clamp(1, 256);
                for k in 1..steps {
                    out.push(cubic([p0, c1, c2, p3], k as f64 / steps as f64));
                }
            }
            if i + 1 < n {
                out.push(p3);
            }
        }
        out
    }
}

/// 3차 베지어 `c`의 `t` 자리.
fn cubic(c: [(f64, f64); 4], t: f64) -> (f64, f64) {
    let u = 1.0 - t;
    let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
    ((0..4).map(|i| c[i].0 * w[i]).sum(), (0..4).map(|i| c[i].1 * w[i]).sum())
}

/// 두 경로 사이 `e`(0–1)의 경로. 꼭짓점 수가 다르면 `a` 그대로.
fn mix_paths(a: &MaskPath, b: &MaskPath, e: f64) -> MaskPath {
    if a.len() != b.len() {
        return a.clone();
    }
    let mix = |x: Point, y: Point| {
        let m = |p: i32, q: i32| (f64::from(p) + (f64::from(q) - f64::from(p)) * e).round() as i32;
        (m(x.0, y.0), m(x.1, y.1))
    };
    MaskPath {
        vertices: a
            .vertices
            .iter()
            .zip(&b.vertices)
            .map(|(u, v)| MaskVertex {
                p: mix(u.p, v.p),
                t_in: mix(u.t_in, v.t_in),
                t_out: mix(u.t_out, v.t_out),
            })
            .collect(),
    }
}

/// 마스크를 위의 마스크들과 합치는 방법(After Effects의 마스크 모드).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MaskMode {
    /// 건너뛴다(다시 켤 수 있게 남겨 둔다).
    None,
    /// 합: `a + m − a·m`.
    #[default]
    Add,
    /// `a · (1 − m)`.
    Subtract,
    /// `a · m`.
    Intersect,
    /// `max(a, m)`.
    Lighten,
    /// `min(a, m)`.
    Darken,
    /// `a + m − 2·a·m`.
    Difference,
}

impl MaskMode {
    /// 메뉴 순서.
    pub const ALL: [MaskMode; 7] = [
        MaskMode::None,
        MaskMode::Add,
        MaskMode::Subtract,
        MaskMode::Intersect,
        MaskMode::Lighten,
        MaskMode::Darken,
        MaskMode::Difference,
    ];

    pub fn name(self) -> &'static str {
        match self {
            MaskMode::None => t!("없음"),
            MaskMode::Add => t!("추가"),
            MaskMode::Subtract => t!("빼기"),
            MaskMode::Intersect => tc!("mask", "교차"),
            MaskMode::Lighten => t!("밝게 하기"),
            MaskMode::Darken => t!("어둡게 하기"),
            MaskMode::Difference => t!("차이"),
        }
    }

    /// 쌓인 덮임 `a`와 이 마스크의 덮임 `m`을 합친 것.
    pub fn combine(self, a: f32, m: f32) -> f32 {
        match self {
            MaskMode::None => a,
            MaskMode::Add => a + m - a * m,
            MaskMode::Subtract => a * (1.0 - m),
            MaskMode::Intersect => a * m,
            MaskMode::Lighten => a.max(m),
            MaskMode::Darken => a.min(m),
            MaskMode::Difference => a + m - 2.0 * a * m,
        }
    }

    /// 첫 활성 마스크일 때의 시작 값: 더하는 모드는 빈 곳(0), 빼는 모드는 화면 전체(1)에서.
    pub fn start(self) -> f32 {
        match self {
            MaskMode::Subtract | MaskMode::Intersect | MaskMode::Darken => 1.0,
            _ => 0.0,
        }
    }
}

/// 마스크 추적 방식(추적 단추 옆 렌치 메뉴).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TrackMethod {
    Position,
    PositionRotation,
    #[default]
    PositionScaleRotation,
}

impl TrackMethod {
    pub const ALL: [TrackMethod; 3] = [
        TrackMethod::Position,
        TrackMethod::PositionRotation,
        TrackMethod::PositionScaleRotation,
    ];

    pub fn name(self) -> &'static str {
        match self {
            TrackMethod::Position => tc!("property", "위치"),
            TrackMethod::PositionRotation => t!("위치 및 회전"),
            TrackMethod::PositionScaleRotation => t!("위치, 비율 및 회전"),
        }
    }
}

/// 마스크의 값(효과 컨트롤의 줄). 모두 키프레임을 가질 수 있다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MaskParam {
    Path,
    Feather,
    Opacity,
    Expansion,
}

impl MaskParam {
    pub const ALL: [MaskParam; 4] = [
        MaskParam::Path,
        MaskParam::Feather,
        MaskParam::Opacity,
        MaskParam::Expansion,
    ];

    pub fn name(self) -> &'static str {
        match self {
            MaskParam::Path => t!("마스크 패스"),
            MaskParam::Feather => t!("마스크 페더"),
            MaskParam::Opacity => t!("마스크 불투명도"),
            MaskParam::Expansion => t!("마스크 확장"),
        }
    }

    /// 값의 범위(0.1 단위, FilmCraft와 같다). 패스는 수가 아니다.
    pub fn range(self) -> (i32, i32) {
        match self {
            MaskParam::Path => (0, 0),
            MaskParam::Feather => (0, 100_000),
            MaskParam::Opacity => (0, 1000),
            MaskParam::Expansion => (-100_000, 100_000),
        }
    }
}

fn is_linear(i: &Interp) -> bool {
    *i == Interp::Linear
}

fn is_third(v: &i32) -> bool {
    *v == DEFAULT_INFLUENCE
}

/// 마스크 패스의 키프레임(그래픽 레이어의 키프레임과 같은 칸).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PathKey {
    /// 원본 시각.
    pub at: Tick,
    pub value: MaskPath,
    /// 이 키프레임을 떠나는 구간의 보간.
    #[serde(default, skip_serializing_if = "is_linear")]
    pub interp: Interp,
    /// 베지어의 영향(1/1000, 기본 1/3).
    #[serde(default = "crate::keyframe::third", skip_serializing_if = "is_third")]
    pub out_influence: i32,
    #[serde(default = "crate::keyframe::third", skip_serializing_if = "is_third")]
    pub in_influence: i32,
}

/// 두 종류 키프레임(패스, 수)을 같은 방법으로 찾는다.
trait Timed {
    fn time(&self) -> Tick;
    fn ease(&self) -> (Interp, i32, i32);
}

impl Timed for PathKey {
    fn time(&self) -> Tick {
        self.at
    }
    fn ease(&self) -> (Interp, i32, i32) {
        (self.interp, self.out_influence, self.in_influence)
    }
}

impl Timed for Keyframe {
    fn time(&self) -> Tick {
        self.at
    }
    fn ease(&self) -> (Interp, i32, i32) {
        (self.interp, self.out_influence, self.in_influence)
    }
}

/// 키프레임들(시각 순서)에서 `at`의 자리: 앞 키프레임과, 보간할 때는 뒤 키프레임과 진행(보간·영향을 반영).
fn locate<K: Timed>(keys: &[K], at: Tick) -> Option<(&K, Option<(&K, f64)>)> {
    let (first, last) = (keys.first()?, keys.last()?);
    if at <= first.time() {
        return Some((first, None));
    }
    if at >= last.time() {
        return Some((last, None));
    }
    let i = keys.partition_point(|k| k.time() <= at);
    let (a, b) = (&keys[i - 1], &keys[i]);
    let ((ia, out, _), (ib, _, inf)) = (a.ease(), b.ease());
    if a.time() == at || ia == Interp::Hold {
        return Some((a, None));
    }
    let u = (at.0 - a.time().0) as f64 / (b.time().0 - a.time().0) as f64;
    Some((a, Some((b, ease((ia, out), (ib, inf), u)))))
}

/// `at`에 들어갈 자리: 같은 시각의 키프레임이면 `Ok`, 아니면 넣을 자리와 이어받을 보간(앞 키프레임의 것, 맨
/// 앞이면 선형, FilmCraft와 같다).
fn slot<K: Timed>(keys: &[K], at: Tick) -> Result<usize, (usize, Interp)> {
    keys.binary_search_by_key(&at, Timed::time)
        .map_err(|i| (i, i.checked_sub(1).map_or(Interp::Linear, |p| keys[p].ease().0)))
}

/// 클립의 마스크 하나.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Mask {
    /// 클립 안에서 하나뿐인 번호(편집이 가리킨다).
    pub uid: u64,
    /// "마스크 (n)".
    pub name: String,
    /// 마스크 패스(키프레임이 없을 때의 값).
    pub path: MaskPath,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path_keys: Vec<PathKey>,
    /// 페더(0.1 클립 픽셀, 0 이상): 가장자리를 가운데로 안팎에 반씩 흐려지는 너비.
    pub feather: i32,
    /// 마스크 불투명도(0.1 %).
    pub opacity: i32,
    /// 확장(0.1 클립 픽셀, 음수면 줄인다).
    pub expansion: i32,
    /// 페더·불투명도·확장의 키프레임(값은 (값, 0)).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub feather_keys: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opacity_keys: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expansion_keys: Vec<Keyframe>,
    /// 반전됨: 마스크 불투명도보다 먼저 적용한다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inverted: bool,
    #[serde(default)]
    pub mode: MaskMode,
    #[serde(default)]
    pub track_method: TrackMethod,
}

impl Mask {
    /// 새 마스크의 기본값(FilmCraft와 같다): 페더 10, 불투명도 100 %, 확장 0, 추가, 위치·비율·회전 추적.
    pub fn new(uid: u64, name: impl Into<String>, path: MaskPath) -> Self {
        Self {
            uid,
            name: name.into(),
            path,
            path_keys: Vec::new(),
            feather: 100,
            opacity: 1000,
            expansion: 0,
            feather_keys: Vec::new(),
            opacity_keys: Vec::new(),
            expansion_keys: Vec::new(),
            inverted: false,
            mode: MaskMode::Add,
            track_method: TrackMethod::default(),
        }
    }

    /// 수 값과 그 키프레임(패스는 `None`).
    fn number(&mut self, p: MaskParam) -> Option<(&mut i32, &mut Vec<Keyframe>)> {
        match p {
            MaskParam::Path => None,
            MaskParam::Feather => Some((&mut self.feather, &mut self.feather_keys)),
            MaskParam::Opacity => Some((&mut self.opacity, &mut self.opacity_keys)),
            MaskParam::Expansion => Some((&mut self.expansion, &mut self.expansion_keys)),
        }
    }

    /// 값에 키프레임이 있는지(시계가 켜져 있는지).
    pub fn animated(&self, p: MaskParam) -> bool {
        match p {
            MaskParam::Path => !self.path_keys.is_empty(),
            MaskParam::Feather => !self.feather_keys.is_empty(),
            MaskParam::Opacity => !self.opacity_keys.is_empty(),
            MaskParam::Expansion => !self.expansion_keys.is_empty(),
        }
    }

    /// 어느 값이든 시간에 따라 바뀌는지.
    pub fn is_animated(&self) -> bool {
        MaskParam::ALL.iter().any(|p| self.animated(*p))
    }

    /// 원본 시각 `at`의 마스크 패스.
    pub fn path_at(&self, at: Tick) -> MaskPath {
        match locate(&self.path_keys, at) {
            None => self.path.clone(),
            Some((a, None)) => a.value.clone(),
            Some((a, Some((b, e)))) => mix_paths(&a.value, &b.value, e),
        }
    }

    /// 원본 시각 `at`의 수 값(0.1 단위). 패스는 0.
    pub fn value_at(&self, p: MaskParam, at: Tick) -> f64 {
        let (value, keys) = match p {
            MaskParam::Path => return 0.0,
            MaskParam::Feather => (self.feather, &self.feather_keys),
            MaskParam::Opacity => (self.opacity, &self.opacity_keys),
            MaskParam::Expansion => (self.expansion, &self.expansion_keys),
        };
        let f = |k: &Keyframe| f64::from(k.value.0);
        match locate(keys, at) {
            None => f64::from(value),
            Some((a, None)) => f(a),
            Some((a, Some((b, e)))) => f(a) + (f(b) - f(a)) * e,
        }
    }

    /// 마스크 패스를 `at`에서 `path`로: 시계가 켜져 있으면 그 자리의 키프레임을 만들거나 고친다.
    fn set_path(&mut self, path: MaskPath, at: Tick) {
        if self.path_keys.is_empty() {
            self.path = path;
            return;
        }
        match slot(&self.path_keys, at) {
            Ok(i) => self.path_keys[i].value = path,
            Err((i, interp)) => self.path_keys.insert(
                i,
                PathKey {
                    at,
                    value: path,
                    interp,
                    out_influence: DEFAULT_INFLUENCE,
                    in_influence: DEFAULT_INFLUENCE,
                },
            ),
        }
    }

    /// 수 값을 `at`에서 `value`로(범위 안으로 맞춘다). 시계가 켜져 있으면 그 자리의 키프레임.
    fn set_number(&mut self, p: MaskParam, value: i32, at: Tick) {
        let (lo, hi) = p.range();
        let Some((fixed, keys)) = self.number(p) else {
            return;
        };
        let value = value.clamp(lo, hi);
        if keys.is_empty() {
            *fixed = value;
            return;
        }
        match slot(keys, at) {
            Ok(i) => keys[i].value = (value, 0),
            Err((i, interp)) => keys.insert(
                i,
                Keyframe {
                    interp,
                    ..Keyframe::new(at, (value, 0))
                },
            ),
        }
    }

    /// 시계를 켜거나 끈다: 켜면 `at`에 지금 값으로 첫 키프레임, 끄면 `at`의 값을 남기고 키프레임을 모두 지운다.
    fn toggle_animation(&mut self, p: MaskParam, at: Tick) {
        if p == MaskParam::Path {
            let now = self.path_at(at);
            if self.path_keys.is_empty() {
                self.path_keys.push(PathKey {
                    at,
                    value: now,
                    interp: Interp::Linear,
                    out_influence: DEFAULT_INFLUENCE,
                    in_influence: DEFAULT_INFLUENCE,
                });
            } else {
                self.path = now;
                self.path_keys.clear();
            }
            return;
        }
        let now = self.value_at(p, at).round() as i32;
        if let Some((fixed, keys)) = self.number(p) {
            if keys.is_empty() {
                keys.push(Keyframe::new(at, (now, 0)));
            } else {
                *fixed = now;
                keys.clear();
            }
        }
    }

    /// `at`에 키프레임이 있으면 지우고 없으면 지금 값으로 찍는다(시계가 켜진 값만). 마지막 것을 지우면 그 값이
    /// 남고 시계가 꺼진다.
    fn toggle_keyframe(&mut self, p: MaskParam, at: Tick) -> Result<(), EditError> {
        if !self.animated(p) {
            return Err(EditError::NotAnimated);
        }
        if p == MaskParam::Path {
            let now = self.path_at(at);
            match slot(&self.path_keys, at) {
                Ok(i) => {
                    self.path_keys.remove(i);
                    if self.path_keys.is_empty() {
                        self.path = now;
                    }
                }
                Err((i, _)) => self.path_keys.insert(
                    i,
                    PathKey {
                        at,
                        value: now,
                        interp: Interp::Linear,
                        out_influence: DEFAULT_INFLUENCE,
                        in_influence: DEFAULT_INFLUENCE,
                    },
                ),
            }
            return Ok(());
        }
        let now = self.value_at(p, at).round() as i32;
        if let Some((fixed, keys)) = self.number(p) {
            match slot(keys, at) {
                Ok(i) => {
                    keys.remove(i);
                    if keys.is_empty() {
                        *fixed = now;
                    }
                }
                Err((i, _)) => keys.insert(i, Keyframe::new(at, (now, 0))),
            }
        }
        Ok(())
    }

    /// 꼭짓점을 바꾸는 편집: 모든 키프레임의 경로에(없으면 고정 값에) `f`를 한다.
    fn reshape(&mut self, f: impl Fn(&mut MaskPath)) {
        if self.path_keys.is_empty() {
            f(&mut self.path);
        }
        for k in &mut self.path_keys {
            f(&mut k.value);
        }
    }
}

/// 마스크가 있는 효과. 지금은 불투명도뿐이다(효과의 마스크는 나중에 [`crate::Fx`]에 둔다).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MaskOwner {
    /// 클립을 오려 내는 불투명도의 마스크([`crate::Clip::masks`]).
    Opacity,
    /// 클립의 `n`번째 효과.
    Fx(usize),
}

/// 모니터에서 고치는 것(작업 내역 이름은 "마스크 변경").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaskChange {
    Mode(MaskMode),
    Inverted(bool),
    TrackMethod(TrackMethod),
    /// 페더·확장 손잡이(재생 헤드의 값, 0.1 단위).
    Value(MaskParam, i32),
}

/// 마스크 편집. 마스크는 번호(`uid`)로 가리키고, 점은 1/100 클립 픽셀이다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MaskEdit {
    /// 새 마스크(기본값, 이름 "마스크 (n)": 있는 가장 큰 n + 1). 꼭짓점은 셋 이상.
    Create {
        path: MaskPath,
    },
    Delete {
        mask: u64,
    },
    Change {
        mask: u64,
        change: MaskChange,
    },
    /// 효과 컨트롤에서 입력하거나 끈 값(0.1 단위).
    SetValue {
        mask: u64,
        param: MaskParam,
        value: i32,
    },
    /// 꼭짓점들을 `delta`만큼 함께 옮긴다.
    MoveVertices {
        mask: u64,
        vertices: Vec<usize>,
        delta: Point,
    },
    /// 꼭짓점의 나가는(`out`) 또는 들어오는 손잡이를 `to`로. 반대 손잡이는 `broken`이 아니면 마주 보게 따라간다.
    MoveHandle {
        mask: u64,
        vertex: usize,
        out: bool,
        to: Point,
        broken: bool,
    },
    Translate {
        mask: u64,
        delta: Point,
    },
    /// `after` 뒤에 모서리 꼭짓점을 `at`에 넣는다. 키프레임이 둘 이상이면 모든 키프레임의 그 자리(이웃 꼭짓점의
    /// 가운데)에 넣고, 재생 헤드의 것만 `at`으로 옮긴다.
    AddVertex {
        mask: u64,
        after: usize,
        at: Point,
    },
    /// 모든 키프레임에서 꼭짓점을 지운다(셋은 남는다).
    DeleteVertex {
        mask: u64,
        vertex: usize,
    },
    /// 모서리 ↔ 부드러운 꼭짓점(접선은 이웃 꼭짓점 방향으로 그 거리의 1/6).
    ConvertVertex {
        mask: u64,
        vertex: usize,
    },
    /// 둥글릴 수 있는 모서리를(`vertices`가 있으면 그중에서) 모든 키프레임에서 반지름 `radius`(0.1 픽셀)로.
    RoundCorners {
        mask: u64,
        radius: i32,
        vertices: Option<Vec<usize>>,
    },
    /// 추적한 경로들을 마스크 패스 키프레임으로.
    Track {
        mask: u64,
        keys: Vec<(Tick, MaskPath)>,
    },
    ToggleAnimation {
        mask: u64,
        param: MaskParam,
    },
    ToggleKeyframe {
        mask: u64,
        param: MaskParam,
    },
}

impl MaskEdit {
    /// 작업 내역의 이름.
    pub fn label(&self) -> &'static str {
        match self {
            MaskEdit::Create { .. } => t!("마스크 만들기"),
            MaskEdit::Delete { .. } => t!("마스크 삭제"),
            MaskEdit::Change { .. } => t!("마스크 변경"),
            MaskEdit::SetValue { .. } => t!("효과 매개변수 변경"),
            MaskEdit::MoveVertices { .. } | MaskEdit::MoveHandle { .. } => t!("마스크 꼭짓점 이동"),
            MaskEdit::Translate { .. } => t!("마스크 이동"),
            MaskEdit::AddVertex { .. } => t!("마스크 꼭짓점 추가"),
            MaskEdit::DeleteVertex { .. } => t!("마스크 꼭짓점 삭제"),
            MaskEdit::ConvertVertex { .. } => t!("마스크 꼭짓점 변환"),
            MaskEdit::RoundCorners { .. } => t!("마스크 모서리 둥글게"),
            MaskEdit::Track { .. } => t!("마스크 추적"),
            MaskEdit::ToggleAnimation { .. } => t!("애니메이션 전환"),
            MaskEdit::ToggleKeyframe { .. } => t!("키프레임 추가/제거"),
        }
    }
}

/// 마스크 목록에 편집 하나(원본 시각 `at`).
fn apply(masks: &mut Vec<Mask>, edit: MaskEdit, at: Tick) -> Result<(), EditError> {
    fn find(masks: &mut [Mask], uid: u64) -> Result<&mut Mask, EditError> {
        masks.iter_mut().find(|m| m.uid == uid).ok_or(EditError::NoMask)
    }
    let corner = |p: Point| MaskVertex {
        p,
        ..MaskVertex::default()
    };
    match edit {
        MaskEdit::Create { path } => {
            if path.len() < 3 {
                return Err(EditError::MaskVertices);
            }
            let uid = masks.iter().map(|m| m.uid).max().unwrap_or(0) + 1;
            // 다음 번호: 지금 언어의 이름 틀("마스크 ({n})")로 지은 이름들 가운데 가장 큰 번호 + 1.
            let template = t!("마스크 ({n})");
            let (head, tail) = template.split_once("{n}").unwrap_or((template, ""));
            let n = masks
                .iter()
                .filter_map(|m| m.name.strip_prefix(head)?.strip_suffix(tail)?.parse::<u64>().ok())
                .max()
                .unwrap_or(0)
                + 1;
            masks.push(Mask::new(uid, tf!("마스크 ({n})", n), path));
        }
        MaskEdit::Delete { mask } => {
            let i = masks.iter().position(|m| m.uid == mask).ok_or(EditError::NoMask)?;
            masks.remove(i);
        }
        MaskEdit::Change { mask, change } => {
            let m = find(masks, mask)?;
            match change {
                MaskChange::Mode(mode) => m.mode = mode,
                MaskChange::Inverted(inverted) => m.inverted = inverted,
                MaskChange::TrackMethod(method) => m.track_method = method,
                MaskChange::Value(param, value) => m.set_number(param, value, at),
            }
        }
        MaskEdit::SetValue { mask, param, value } => find(masks, mask)?.set_number(param, value, at),
        MaskEdit::MoveVertices { mask, vertices, delta } => {
            let m = find(masks, mask)?;
            let mut path = m.path_at(at);
            for i in vertices {
                let v = path.vertices.get_mut(i).ok_or(EditError::NoMask)?;
                v.p = (v.p.0 + delta.0, v.p.1 + delta.1);
            }
            m.set_path(path, at);
        }
        MaskEdit::MoveHandle {
            mask,
            vertex,
            out,
            to,
            broken,
        } => {
            let m = find(masks, mask)?;
            let mut path = m.path_at(at);
            let v = path.vertices.get_mut(vertex).ok_or(EditError::NoMask)?;
            let (tangent, opposite) = ((to.0 - v.p.0, to.1 - v.p.1), (v.p.0 - to.0, v.p.1 - to.1));
            let (moved, other) = if out {
                (&mut v.t_out, &mut v.t_in)
            } else {
                (&mut v.t_in, &mut v.t_out)
            };
            *moved = tangent;
            if !broken {
                *other = opposite;
            }
            m.set_path(path, at);
        }
        MaskEdit::Translate { mask, delta } => {
            let m = find(masks, mask)?;
            let path = m.path_at(at).translated(delta);
            m.set_path(path, at);
        }
        MaskEdit::AddVertex { mask, after, at: point } => {
            let m = find(masks, mask)?;
            let n = m.path_at(at).len();
            if n == 0 {
                return Err(EditError::NoMask);
            }
            // 넣기 전 길이로 맞춰 둔다(늘어난 경로에서도 맞는 자리다).
            let i = (after + 1).min(n);
            let morphs = m.path_keys.len() > 1;
            if morphs {
                // 모든 키프레임이 계속 보간되도록 같은 자리에 넣는다.
                for k in &mut m.path_keys {
                    let len = k.value.len();
                    if len == 0 {
                        continue;
                    }
                    let (a, b) = (
                        k.value.vertices[after.min(len - 1)].p,
                        k.value.vertices[i.min(len) % len].p,
                    );
                    let mid = (
                        ((f64::from(a.0) + f64::from(b.0)) / 2.0).round() as i32,
                        ((f64::from(a.1) + f64::from(b.1)) / 2.0).round() as i32,
                    );
                    k.value.vertices.insert(i.min(len), corner(mid));
                }
            }
            let mut path = m.path_at(at);
            if morphs {
                if let Some(v) = path.vertices.get_mut(i) {
                    *v = corner(point);
                }
            } else {
                path.vertices.insert(i.min(path.len()), corner(point));
            }
            m.set_path(path, at);
        }
        MaskEdit::DeleteVertex { mask, vertex } => {
            let m = find(masks, mask)?;
            let n = m.path_at(at).len();
            if vertex >= n {
                return Err(EditError::NoMask);
            }
            if n <= 3 {
                return Err(EditError::MaskVertices);
            }
            m.reshape(|p| {
                if vertex < p.len() {
                    p.vertices.remove(vertex);
                }
            });
        }
        MaskEdit::ConvertVertex { mask, vertex } => {
            let m = find(masks, mask)?;
            let mut path = m.path_at(at);
            let n = path.len();
            let v = *path.vertices.get(vertex).ok_or(EditError::NoMask)?;
            path.vertices[vertex] = if v.is_corner() {
                // 부드럽게: 이웃 꼭짓점을 잇는 방향으로, 그 거리의 1/6.
                let (prev, next) = (
                    to_px(path.vertices[(vertex + n - 1) % n].p),
                    to_px(path.vertices[(vertex + 1) % n].p),
                );
                MaskVertex::smooth(to_px(v.p), ((next.0 - prev.0) / 6.0, (next.1 - prev.1) / 6.0))
            } else {
                corner(v.p)
            };
            m.set_path(path, at);
        }
        MaskEdit::RoundCorners { mask, radius, vertices } => {
            let m = find(masks, mask)?;
            let mut corners = m.path_at(at).roundable_corners();
            if let Some(only) = vertices {
                corners.retain(|i| only.contains(i));
            }
            if corners.is_empty() || radius <= 0 {
                return Err(EditError::Unchanged);
            }
            let radius = f64::from(radius) / 10.0;
            m.reshape(|p| *p = p.with_rounded_corners(radius, &corners));
        }
        MaskEdit::Track { mask, keys } => {
            let m = find(masks, mask)?;
            if m.path_keys.is_empty()
                && let Some((t, path)) = keys.first()
            {
                // 시계를 켜고 첫 키프레임을 찍는다.
                m.path_keys.push(PathKey {
                    at: *t,
                    value: path.clone(),
                    interp: Interp::Linear,
                    out_influence: DEFAULT_INFLUENCE,
                    in_influence: DEFAULT_INFLUENCE,
                });
            }
            for (t, path) in keys {
                m.set_path(path, t);
            }
        }
        MaskEdit::ToggleAnimation { mask, param } => find(masks, mask)?.toggle_animation(param, at),
        MaskEdit::ToggleKeyframe { mask, param } => find(masks, mask)?.toggle_keyframe(param, at)?,
    }
    Ok(())
}

impl Sequence {
    /// 영상 클립의 마스크를 고친다(잠긴 트랙은 거부). 값은 재생 헤드 `at`(클립 안으로 맞춘다)의 원본 시각에
    /// 넣고, 시계가 켜진 값은 그 자리의 키프레임이 된다. 바뀐 것이 없으면 [`EditError::Unchanged`].
    pub fn edit_mask(&mut self, clip: ClipId, owner: MaskOwner, edit: MaskEdit, at: SeqFrame) -> Result<(), EditError> {
        let rate = self.frame_rate();
        if self.clip(clip).ok_or(EditError::ClipNotFound(clip))?.0.kind != TrackKind::Video {
            return Err(EditError::NoClipForEffect);
        }
        let target = self.fx_target(clip)?;
        let tick = target.key_time(at, rate);
        let masks = match owner {
            MaskOwner::Opacity => &mut target.masks,
            // 효과의 마스크는 아직 없다.
            MaskOwner::Fx(_) => return Err(EditError::NoEffect),
        };
        let before = masks.clone();
        apply(masks, edit, tick)?;
        if *masks == before {
            Err(EditError::Unchanged)
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() < 0.011 && (a.1 - b.1).abs() < 0.011
    }

    #[test]
    fn ellipse_flattens_onto_the_ellipse() {
        let p = MaskPath::ellipse((100.0, 50.0), (40.0, 20.0));
        let pts = p.flatten(0.05);
        assert!(pts.len() > 16, "{}", pts.len());
        for q in &pts {
            let e = ((q.0 - 100.0) / 40.0).powi(2) + ((q.1 - 50.0) / 20.0).powi(2);
            assert!((e - 1.0).abs() < 0.01, "{q:?} off the ellipse: {e}");
        }
    }

    #[test]
    fn polygon_flattens_to_its_corners() {
        let p = MaskPath::rect(0.0, 0.0, 10.0, 5.0);
        assert_eq!(p.flatten(0.1), vec![(0.0, 0.0), (10.0, 0.0), (10.0, 5.0), (0.0, 5.0)]);
    }

    #[test]
    fn rounded_rect_corners_are_quarter_circles() {
        let p = MaskPath::rounded_rect(0.0, 0.0, 100.0, 60.0, 20.0);
        assert_eq!(p.len(), 8);
        // 왼쪽 위 모서리: (20, 20)을 가운데로 한 반지름 20의 사분원. 변은 곧게 남는다.
        let pts = p.flatten(0.01);
        let mut on_arc = 0;
        for q in &pts {
            let (cx, cy) = (q.0.clamp(20.0, 80.0), q.1.clamp(20.0, 40.0));
            if (q.0 - cx).abs() > 1e-9 && (q.1 - cy).abs() > 1e-9 {
                on_arc += 1;
                let d = (q.0 - cx).hypot(q.1 - cy);
                assert!((d - 20.0).abs() < 0.03, "{q:?} is {d} from its corner centre");
            }
            assert!(q.0 >= -1e-9 && q.0 <= 100.0 + 1e-9 && q.1 >= -1e-9 && q.1 <= 60.0 + 1e-9);
        }
        assert!(on_arc >= 8, "{on_arc} arc points");
        assert!(
            pts.iter().all(|q| q.0 + q.1 > 5.0),
            "the corner at (0, 0) is rounded off"
        );
        assert_eq!(
            MaskPath::rounded_rect(0.0, 0.0, 10.0, 5.0, 0.0),
            MaskPath::rect(0.0, 0.0, 10.0, 5.0)
        );
    }

    #[test]
    fn rounding_clamps_to_half_an_edge_and_ignores_curves_and_hostile_input() {
        // 도형보다 큰 반지름은 경기장 모양: 원호가 변의 가운데에서 만난다.
        let p = MaskPath::rounded_rect(0.0, 0.0, 100.0, 40.0, 1e9);
        assert_eq!(p.len(), 8);
        assert!(p.vertices.iter().any(|v| v.p == (0, 2000)), "{:?}", p.vertices);
        let tri = MaskPath::polygon(&[(0.0, 0.0), (100.0, 0.0), (50.0, 86.6)]);
        let r = tri.with_rounded_corners(10.0, &tri.roundable_corners());
        assert_eq!(r.len(), 6);
        assert!(r.vertices.iter().all(|v| v.p.1 >= 0));
        // 타원에는 날카로운 모서리가 없다. 이상한 반지름·번호는 해가 없다.
        let e = MaskPath::ellipse((50.0, 50.0), (30.0, 20.0));
        assert!(e.roundable_corners().is_empty());
        assert_eq!(e.with_rounded_corners(10.0, &[0, 1, 2, 3]), e);
        let sq = MaskPath::rect(0.0, 0.0, 10.0, 10.0);
        assert_eq!(sq.with_rounded_corners(5.0, &[usize::MAX, 99]), sq);
        for bad in [f64::NAN, f64::INFINITY, -3.0, 0.0] {
            let q = sq.with_rounded_corners(bad, &[0]);
            assert_eq!(q.len(), 5, "a listed corner always splits in two");
            assert!(q.vertices.iter().all(MaskVertex::is_corner));
        }
        // 곧은 자리의 꼭짓점은 같은 자리의 두 모서리가 되어 꼭짓점 수가 같게 남는다.
        let line = MaskPath::polygon(&[(0.0, 0.0), (5.0, 0.0), (10.0, 0.0), (5.0, 5.0)]);
        let q = line.with_rounded_corners(2.0, &[1]);
        assert_eq!(q.len(), 5);
        assert_eq!(q.vertices[1].p, q.vertices[2].p);
    }

    #[test]
    fn path_keyframes_interpolate_vertexwise_and_hold_on_count_changes() {
        let a = MaskPath::rect(0.0, 0.0, 10.0, 10.0);
        let mut m = Mask::new(1, "마스크 (1)", a.clone());
        apply_at(
            &mut m,
            MaskEdit::ToggleAnimation {
                mask: 1,
                param: MaskParam::Path,
            },
            0,
        );
        apply_at(
            &mut m,
            MaskEdit::Translate {
                mask: 1,
                delta: (10_000, 2000),
            },
            100,
        );
        let mid = m.path_at(Tick(50));
        assert!(near(to_px(mid.vertices[0].p), (50.0, 10.0)), "{mid:?}");
        assert!(near(to_px(mid.vertices[2].p), (60.0, 20.0)));
        // 꼭짓점 수가 다르면 다음 키프레임까지 앞 경로.
        m.path_keys.push(PathKey {
            at: Tick(300),
            value: MaskPath::polygon(&[(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)]),
            interp: Interp::Linear,
            out_influence: DEFAULT_INFLUENCE,
            in_influence: DEFAULT_INFLUENCE,
        });
        assert_eq!(m.path_at(Tick(250)), m.path_keys[1].value);
        assert_eq!(m.path_at(Tick(300)).len(), 3);
        // 홀드와 베지어도 다른 키프레임처럼.
        m.path_keys[0].interp = Interp::Hold;
        assert_eq!(m.path_at(Tick(99)), a);
    }

    fn apply_at(m: &mut Mask, edit: MaskEdit, at: i64) {
        let mut list = vec![m.clone()];
        apply(&mut list, edit, Tick(at)).unwrap();
        *m = list.remove(0);
    }

    #[test]
    fn numbers_set_at_the_playhead_become_keys_when_animated() {
        let mut m = Mask::new(1, "마스크 (1)", MaskPath::rect(0.0, 0.0, 10.0, 10.0));
        let set = |value| MaskEdit::SetValue {
            mask: 1,
            param: MaskParam::Feather,
            value,
        };
        // 범위 밖은 맞춘다. 시계가 꺼져 있으면 고정 값.
        apply_at(&mut m, set(-50), 40);
        assert_eq!((m.feather, m.feather_keys.len()), (0, 0));
        apply_at(
            &mut m,
            MaskEdit::ToggleAnimation {
                mask: 1,
                param: MaskParam::Feather,
            },
            0,
        );
        apply_at(&mut m, set(400), 100);
        assert_eq!(m.value_at(MaskParam::Feather, Tick(50)), 200.0);
        // 키프레임 끄기: 마지막을 지우면 그 값이 남는다.
        apply_at(
            &mut m,
            MaskEdit::ToggleKeyframe {
                mask: 1,
                param: MaskParam::Feather,
            },
            0,
        );
        apply_at(
            &mut m,
            MaskEdit::ToggleKeyframe {
                mask: 1,
                param: MaskParam::Feather,
            },
            100,
        );
        assert_eq!((m.feather, m.feather_keys.len()), (400, 0));
        let mut list = vec![m];
        assert_eq!(
            apply(
                &mut list,
                MaskEdit::ToggleKeyframe {
                    mask: 1,
                    param: MaskParam::Opacity
                },
                Tick(0)
            ),
            Err(EditError::NotAnimated)
        );
    }

    #[test]
    fn topology_edits_reach_every_keyframe() {
        let mut m = Mask::new(1, "마스크 (1)", MaskPath::rect(0.0, 0.0, 100.0, 100.0));
        apply_at(
            &mut m,
            MaskEdit::ToggleAnimation {
                mask: 1,
                param: MaskParam::Path,
            },
            0,
        );
        apply_at(
            &mut m,
            MaskEdit::Translate {
                mask: 1,
                delta: (1000, 0),
            },
            100,
        );
        // 꼭짓점 더하기: 다른 키프레임에는 이웃의 가운데, 재생 헤드에는 누른 자리.
        apply_at(
            &mut m,
            MaskEdit::AddVertex {
                mask: 1,
                after: 0,
                at: (5000, -1000),
            },
            100,
        );
        assert_eq!(m.path_keys[0].value.vertices[1].p, (5000, 0));
        assert_eq!(m.path_keys[1].value.vertices[1].p, (5000, -1000));
        apply_at(&mut m, MaskEdit::DeleteVertex { mask: 1, vertex: 1 }, 50);
        assert!(m.path_keys.iter().all(|k| k.value.len() == 4));
        apply_at(
            &mut m,
            MaskEdit::RoundCorners {
                mask: 1,
                radius: 100,
                vertices: None,
            },
            0,
        );
        assert!(m.path_keys.iter().all(|k| k.value.len() == 8));
        // 꼭짓점은 셋 남는다.
        let mut tri = vec![Mask::new(
            1,
            "마스크 (1)",
            MaskPath::polygon(&[(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)]),
        )];
        assert_eq!(
            apply(&mut tri, MaskEdit::DeleteVertex { mask: 1, vertex: 0 }, Tick(0)),
            Err(EditError::MaskVertices)
        );
    }

    #[test]
    fn vertices_and_handles_move_like_filmcraft() {
        let mut m = Mask::new(1, "마스크 (1)", MaskPath::rect(0.0, 0.0, 60.0, 60.0));
        apply_at(&mut m, MaskEdit::ConvertVertex { mask: 1, vertex: 1 }, 0);
        // 이웃 (0, 0)과 (60, 60)을 잇는 방향의 1/6.
        assert_eq!(
            (m.path.vertices[1].t_out, m.path.vertices[1].t_in),
            ((1000, 1000), (-1000, -1000))
        );
        let handle = |broken| MaskEdit::MoveHandle {
            mask: 1,
            vertex: 1,
            out: true,
            to: (6000, -2000),
            broken,
        };
        apply_at(&mut m, handle(false), 0);
        assert_eq!(
            (m.path.vertices[1].t_out, m.path.vertices[1].t_in),
            ((0, -2000), (0, 2000))
        );
        apply_at(&mut m, MaskEdit::ConvertVertex { mask: 1, vertex: 1 }, 0);
        assert!(m.path.vertices[1].is_corner());
        apply_at(
            &mut m,
            MaskEdit::MoveVertices {
                mask: 1,
                vertices: vec![0, 2],
                delta: (-100, 50),
            },
            0,
        );
        assert_eq!((m.path.vertices[0].p, m.path.vertices[2].p), ((-100, 50), (5900, 6050)));
    }

    #[test]
    fn names_count_up_from_the_highest_and_modes_combine() {
        let mut masks = Vec::new();
        let square = || MaskEdit::Create {
            path: MaskPath::rect(0.0, 0.0, 1.0, 1.0),
        };
        for _ in 0..3 {
            apply(&mut masks, square(), Tick(0)).unwrap();
        }
        apply(&mut masks, MaskEdit::Delete { mask: 1 }, Tick(0)).unwrap();
        apply(&mut masks, MaskEdit::Delete { mask: 2 }, Tick(0)).unwrap();
        apply(&mut masks, square(), Tick(0)).unwrap();
        let names: Vec<(u64, &str)> = masks.iter().map(|m| (m.uid, m.name.as_str())).collect();
        assert_eq!(names, [(3, "마스크 (3)"), (4, "마스크 (4)")]);
        assert_eq!(
            apply(&mut masks, MaskEdit::Delete { mask: 9 }, Tick(0)),
            Err(EditError::NoMask)
        );
        let line = MaskEdit::Create {
            path: MaskPath::polygon(&[(0.0, 0.0), (1.0, 1.0)]),
        };
        assert_eq!(apply(&mut masks, line, Tick(0)), Err(EditError::MaskVertices));
        assert_eq!(MaskMode::Add.combine(0.0, 0.5), 0.5);
        assert_eq!(MaskMode::Subtract.combine(1.0, 0.25), 0.75);
        assert_eq!(MaskMode::Intersect.combine(0.5, 0.5), 0.25);
        assert_eq!(MaskMode::Difference.combine(1.0, 1.0), 0.0);
        assert_eq!((MaskMode::Darken.start(), MaskMode::Lighten.start()), (1.0, 0.0));
    }

    #[test]
    fn masks_round_trip_and_defaults_stay_out_of_the_file() {
        let m = Mask::new(1, "마스크 (1)", MaskPath::rect(0.0, 0.0, 1.5, 1.0));
        let text = serde_json::to_string(&m).unwrap();
        assert_eq!(
            text,
            r#"{"uid":1,"name":"마스크 (1)","path":{"vertices":[{"p":[0,0]},{"p":[150,0]},{"p":[150,100]},{"p":[0,100]}]},"feather":100,"opacity":1000,"expansion":0,"mode":"Add","track_method":"PositionScaleRotation"}"#
        );
        let mut keyed = Mask::new(2, "마스크 (2)", MaskPath::ellipse((5.0, 5.0), (3.0, 2.0)));
        keyed.inverted = true;
        keyed.mode = MaskMode::Subtract;
        apply_at(
            &mut keyed,
            MaskEdit::ToggleAnimation {
                mask: 2,
                param: MaskParam::Path,
            },
            10,
        );
        apply_at(
            &mut keyed,
            MaskEdit::ToggleAnimation {
                mask: 2,
                param: MaskParam::Opacity,
            },
            10,
        );
        let back: Mask = serde_json::from_str(&serde_json::to_string(&keyed).unwrap()).unwrap();
        assert_eq!(back, keyed);
    }
}
