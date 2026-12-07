//! 그래픽의 시간과 디자인(FilmCraft `crates/project/src/graphic_design.rs`·`keyframe.rs`와 같다): 레이어 매개변수의
//! 키프레임, 글자별 스타일, 반응형 디자인(위치 고정·인트로/아웃트로), 롤·크롤.
//!
//! - **시각**은 모두 클립의 원본 시각(틱)이다(다른 키프레임과 같다). 속도를 바꾸면 그만큼 빨라지고, 역방향이면
//!   거꾸로 돈다.
//! - **키프레임**: 숫자·각도·점·색은 보간하고(각도는 돌아가지 않고, 색은 sRGB 그대로), 글은 다음 키프레임까지
//!   그대로다. 보간은 선형·고정·베지어·자동 베지어·연속 베지어·천천히 들어가기·천천히 나오기.
//! - **글자별 스타일**: 글자(유니코드 스칼라) 범위마다 덮어쓰는 값. 글을 고치면 바뀐 덩어리 앞뒤를 맞춰 따라간다.
//! - **위치 고정**: 레이어의 가장자리를 다른 레이어나 비디오 프레임의 같은 가장자리에 붙인다(경계는 글자 엔진이
//!   재므로 [`resolve_pins`]는 경계를 받는다).
//! - **인트로·아웃트로**: 클립을 늘이거나 줄여도 처음과 끝의 움직임은 그대로이고 가운데가 늘어난다.
//! - **롤·크롤**: 내용 전체를 위로(롤) 또는 옆으로(크롤) 옮긴다.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::graphic::{Content, GraphicLayer, Rgba, StrokeKind, TextLayer};

/// 키프레임을 둘 수 있는 매개변수.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Param {
    Text,
    FontSize,
    Tracking,
    Leading,
    BaselineShift,
    BoxWidth,
    BoxHeight,
    ShapeSize,
    Sides,
    CornerRadius,
    FillColor,
    GradientStart,
    GradientEnd,
    GradientAngle,
    StrokeColor,
    StrokeWidth,
    Stroke2Color,
    Stroke2Width,
    BackgroundColor,
    BackgroundOpacity,
    BackgroundSize,
    BackgroundRadius,
    ShadowColor,
    ShadowOpacity,
    ShadowAngle,
    ShadowDistance,
    ShadowSize,
    ShadowBlur,
    Position,
    Anchor,
    Scale,
    ScaleWidth,
    Rotation,
    Opacity,
}

impl Param {
    pub const ALL: [Param; 34] = [
        Param::Text,
        Param::FontSize,
        Param::Tracking,
        Param::Leading,
        Param::BaselineShift,
        Param::BoxWidth,
        Param::BoxHeight,
        Param::ShapeSize,
        Param::Sides,
        Param::CornerRadius,
        Param::FillColor,
        Param::GradientStart,
        Param::GradientEnd,
        Param::GradientAngle,
        Param::StrokeColor,
        Param::StrokeWidth,
        Param::Stroke2Color,
        Param::Stroke2Width,
        Param::BackgroundColor,
        Param::BackgroundOpacity,
        Param::BackgroundSize,
        Param::BackgroundRadius,
        Param::ShadowColor,
        Param::ShadowOpacity,
        Param::ShadowAngle,
        Param::ShadowDistance,
        Param::ShadowSize,
        Param::ShadowBlur,
        Param::Position,
        Param::Anchor,
        Param::Scale,
        Param::ScaleWidth,
        Param::Rotation,
        Param::Opacity,
    ];
}

/// 매개변수의 값(숫자는 0.1 단위).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Value {
    Num(i32),
    Point(i32, i32),
    Color(Rgba),
    Text(String),
}

/// 키프레임에서 다음 키프레임까지 가는 방법.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Interp {
    #[default]
    Linear,
    Hold,
    Bezier,
    AutoBezier,
    ContinuousBezier,
    EaseIn,
    EaseOut,
}

/// 키프레임 하나.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Key {
    /// 원본 시각(틱).
    pub at: i64,
    pub value: Value,
    /// 이 키프레임을 떠나는 구간의 보간.
    #[serde(default)]
    pub interp: Interp,
    /// 베지어의 영향(1/1000, 기본 1/3).
    #[serde(default = "third")]
    pub out_influence: i32,
    #[serde(default = "third")]
    pub in_influence: i32,
}

fn third() -> i32 {
    333
}

impl Key {
    pub fn new(at: i64, value: Value, interp: Interp) -> Key {
        Key {
            at,
            value,
            interp,
            out_influence: 333,
            in_influence: 333,
        }
    }
}

/// 3차 베지어 시간 곡선(CSS의 cubic-bezier와 같다): `u`(0–1)에서의 진행.
fn cubic(x1: f64, y1: f64, x2: f64, y2: f64, u: f64) -> f64 {
    let b = |s: f64, p1: f64, p2: f64| {
        let r = 1.0 - s;
        3.0 * r * r * s * p1 + 3.0 * r * s * s * p2 + s * s * s
    };
    let db = |s: f64, p1: f64, p2: f64| {
        let r = 1.0 - s;
        3.0 * r * r * p1 + 6.0 * r * s * (p2 - p1) + 3.0 * s * s * (1.0 - p2)
    };
    let mut s = u;
    let mut ok = false;
    for _ in 0..8 {
        let x = b(s, x1, x2) - u;
        if x.abs() <= 1e-7 {
            ok = true;
            break;
        }
        let d = db(s, x1, x2);
        if d.abs() < 1e-9 {
            break;
        }
        let next = s - x / d;
        if !(0.0..=1.0).contains(&next) {
            break;
        }
        s = next;
    }
    if !ok && (b(s, x1, x2) - u).abs() > 1e-7 {
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..60 {
            s = (lo + hi) / 2.0;
            if b(s, x1, x2) < u {
                lo = s;
            } else {
                hi = s;
            }
        }
    }
    b(s, y1, y2)
}

/// 두 키프레임 사이 `u`(0–1)의 진행.
fn ease(a: &Key, b: &Key, u: f64) -> f64 {
    use Interp::*;
    let out_ease = matches!(a.interp, Bezier | AutoBezier | ContinuousBezier | EaseOut);
    let in_ease = matches!(b.interp, Bezier | AutoBezier | ContinuousBezier | EaseIn)
        || matches!(a.interp, Bezier | ContinuousBezier);
    if !out_ease && !in_ease {
        return u;
    }
    let influence = |v: i32| (f64::from(v) / 1000.0).clamp(0.01, 1.0);
    let (x1, y1) = if out_ease {
        (influence(a.out_influence), 0.0)
    } else {
        (1.0 / 3.0, 1.0 / 3.0)
    };
    let (x2, y2) = if in_ease {
        (1.0 - influence(b.in_influence), 1.0)
    } else {
        (2.0 / 3.0, 2.0 / 3.0)
    };
    cubic(x1, y1, x2, y2, u)
}

fn mix(a: i32, b: i32, e: f64) -> i32 {
    (f64::from(a) + (f64::from(b) - f64::from(a)) * e).round() as i32
}

/// 키프레임들의 `t`에서의 값.
pub fn value_at(keys: &[Key], t: i64) -> Option<Value> {
    let first = keys.first()?;
    let last = keys.last()?;
    if t <= first.at {
        return Some(first.value.clone());
    }
    if t >= last.at {
        return Some(last.value.clone());
    }
    let i = keys.partition_point(|k| k.at <= t);
    let (a, b) = (&keys[i - 1], &keys[i]);
    if a.at == t || a.interp == Interp::Hold {
        return Some(a.value.clone());
    }
    let u = (t - a.at) as f64 / (b.at - a.at) as f64;
    let e = ease(a, b, u);
    Some(match (&a.value, &b.value) {
        (Value::Num(x), Value::Num(y)) => Value::Num(mix(*x, *y, e)),
        (Value::Point(x0, y0), Value::Point(x1, y1)) => Value::Point(mix(*x0, *x1, e), mix(*y0, *y1, e)),
        (Value::Color(c0), Value::Color(c1)) => {
            Value::Color([0, 1, 2, 3].map(|k| mix(i32::from(c0[k]), i32::from(c1[k]), e).clamp(0, 255) as u8))
        }
        _ => a.value.clone(),
    })
}

impl GraphicLayer {
    /// 매개변수의 지금 값(그 종류의 레이어가 아니면 `None`). 위치가 정해지지 않았으면 캔버스 가운데(`canvas`).
    pub fn get(&self, p: Param, canvas: (u32, u32)) -> Option<Value> {
        let l = &self.look;
        let tr = &self.transform;
        let text = self.as_text();
        let shape = self.as_shape();
        Some(match p {
            Param::Text => Value::Text(text?.text.clone()),
            Param::FontSize => Value::Num(text?.size),
            Param::Tracking => Value::Num(text?.tracking),
            Param::Leading => Value::Num(text?.leading),
            Param::BaselineShift => Value::Num(text?.baseline_shift),
            Param::BoxWidth => Value::Num(text?.box_width),
            Param::BoxHeight => Value::Num(text?.box_height),
            Param::ShapeSize => Value::Point(shape?.size.0, shape?.size.1),
            Param::Sides => Value::Num(shape?.sides),
            Param::CornerRadius => Value::Num(shape?.corner_radius),
            Param::FillColor => Value::Color(l.fill_color),
            Param::GradientStart => Value::Color(l.gradient_start),
            Param::GradientEnd => Value::Color(l.gradient_end),
            Param::GradientAngle => Value::Num(l.gradient_angle),
            Param::StrokeColor => Value::Color(l.stroke.color),
            Param::StrokeWidth => Value::Num(l.stroke.width),
            Param::Stroke2Color => Value::Color(l.stroke2.color),
            Param::Stroke2Width => Value::Num(l.stroke2.width),
            Param::BackgroundColor => Value::Color(l.background_color),
            Param::BackgroundOpacity => Value::Num(l.background_opacity),
            Param::BackgroundSize => Value::Num(l.background_size),
            Param::BackgroundRadius => Value::Num(l.background_radius),
            Param::ShadowColor => Value::Color(l.shadow_color),
            Param::ShadowOpacity => Value::Num(l.shadow_opacity),
            Param::ShadowAngle => Value::Num(l.shadow_angle),
            Param::ShadowDistance => Value::Num(l.shadow_distance),
            Param::ShadowSize => Value::Num(l.shadow_size),
            Param::ShadowBlur => Value::Num(l.shadow_blur),
            Param::Position => {
                let (x, y) = tr.position.unwrap_or(((canvas.0 * 5) as i32, (canvas.1 * 5) as i32));
                Value::Point(x, y)
            }
            Param::Anchor => Value::Point(tr.anchor.0, tr.anchor.1),
            Param::Scale => Value::Num(tr.scale),
            Param::ScaleWidth => Value::Num(tr.scale_width),
            Param::Rotation => Value::Num(tr.rotation),
            Param::Opacity => Value::Num(tr.opacity),
        })
    }

    /// 매개변수의 고정 값을 바꾼다(종류가 맞지 않으면 그대로).
    pub fn put(&mut self, p: Param, v: &Value) {
        let num = |v: &Value| match v {
            Value::Num(n) => Some(*n),
            _ => None,
        };
        let color = |v: &Value| match v {
            Value::Color(c) => Some(*c),
            _ => None,
        };
        let point = |v: &Value| match v {
            Value::Point(x, y) => Some((*x, *y)),
            _ => None,
        };
        let set = |slot: &mut i32, v: &Value| {
            if let Some(n) = num(v) {
                *slot = n;
            }
        };
        let paint = |slot: &mut Rgba, v: &Value| {
            if let Some(c) = color(v) {
                *slot = c;
            }
        };
        match (&mut self.content, p) {
            (Content::Text(t), Param::Text) => {
                if let Value::Text(s) = v {
                    t.text = s.clone();
                }
            }
            (Content::Text(t), Param::FontSize) => set(&mut t.size, v),
            (Content::Text(t), Param::Tracking) => set(&mut t.tracking, v),
            (Content::Text(t), Param::Leading) => set(&mut t.leading, v),
            (Content::Text(t), Param::BaselineShift) => set(&mut t.baseline_shift, v),
            (Content::Text(t), Param::BoxWidth) => set(&mut t.box_width, v),
            (Content::Text(t), Param::BoxHeight) => set(&mut t.box_height, v),
            (Content::Shape(s), Param::ShapeSize) => {
                if let Some(p) = point(v) {
                    s.size = p;
                }
            }
            (Content::Shape(s), Param::Sides) => set(&mut s.sides, v),
            (Content::Shape(s), Param::CornerRadius) => set(&mut s.corner_radius, v),
            _ => {}
        }
        let l = &mut self.look;
        let tr = &mut self.transform;
        match p {
            Param::FillColor => paint(&mut l.fill_color, v),
            Param::GradientStart => paint(&mut l.gradient_start, v),
            Param::GradientEnd => paint(&mut l.gradient_end, v),
            Param::GradientAngle => set(&mut l.gradient_angle, v),
            Param::StrokeColor => paint(&mut l.stroke.color, v),
            Param::StrokeWidth => set(&mut l.stroke.width, v),
            Param::Stroke2Color => paint(&mut l.stroke2.color, v),
            Param::Stroke2Width => set(&mut l.stroke2.width, v),
            Param::BackgroundColor => paint(&mut l.background_color, v),
            Param::BackgroundOpacity => set(&mut l.background_opacity, v),
            Param::BackgroundSize => set(&mut l.background_size, v),
            Param::BackgroundRadius => set(&mut l.background_radius, v),
            Param::ShadowColor => paint(&mut l.shadow_color, v),
            Param::ShadowOpacity => set(&mut l.shadow_opacity, v),
            Param::ShadowAngle => set(&mut l.shadow_angle, v),
            Param::ShadowDistance => set(&mut l.shadow_distance, v),
            Param::ShadowSize => set(&mut l.shadow_size, v),
            Param::ShadowBlur => set(&mut l.shadow_blur, v),
            Param::Position => {
                if let Some(p) = point(v) {
                    tr.position = Some(p);
                }
            }
            Param::Anchor => {
                if let Some(p) = point(v) {
                    tr.anchor = p;
                }
            }
            Param::Scale => set(&mut tr.scale, v),
            Param::ScaleWidth => set(&mut tr.scale_width, v),
            Param::Rotation => set(&mut tr.rotation, v),
            Param::Opacity => set(&mut tr.opacity, v),
            _ => {}
        }
    }

    /// 키프레임이 있는 매개변수인지.
    pub fn is_animated(&self, p: Param) -> bool {
        self.keys.get(&p).is_some_and(|k| !k.is_empty())
    }

    /// `t`(원본 시각)에 보이는 모습: 키프레임이 있는 값은 그 시각의 값으로 바꾸고 키프레임은 뺀다.
    pub fn evaluated(&self, t: i64) -> GraphicLayer {
        let mut out = self.clone();
        out.keys = BTreeMap::new();
        for (p, keys) in &self.keys {
            if let Some(v) = value_at(keys, t) {
                out.put(*p, &v);
            }
        }
        out
    }

    /// `t`에 값 `v`를 둔다: 키프레임이 있으면 그 자리의 키프레임을 바꾸거나 넣고(앞 키프레임의 보간을 잇는다),
    /// 없으면 고정 값을 바꾼다.
    pub fn set_at(&mut self, p: Param, t: i64, v: Value) {
        let Some(keys) = self.keys.get_mut(&p).filter(|k| !k.is_empty()) else {
            self.put(p, &v);
            return;
        };
        match keys.binary_search_by_key(&t, |k| k.at) {
            Ok(i) => keys[i].value = v,
            Err(i) => {
                let interp = if i == 0 { Interp::Linear } else { keys[i - 1].interp };
                keys.insert(i, Key::new(t, v, interp));
            }
        }
    }

    /// 시계(애니메이션 켜기·끄기): 켜면 `t`에 지금 값으로 키프레임 하나, 끄면 `t`의 값을 고정 값으로 하고
    /// 키프레임을 모두 지운다.
    pub fn toggle_animation(&mut self, p: Param, t: i64, canvas: (u32, u32)) {
        if self.is_animated(p) {
            let v = self.keys.get(&p).and_then(|k| value_at(k, t));
            self.keys.remove(&p);
            if let Some(v) = v {
                self.put(p, &v);
            }
        } else if let Some(v) = self.get(p, canvas) {
            self.keys.insert(p, vec![Key::new(t, v, Interp::Linear)]);
        }
    }

    /// 키프레임 추가/제거(◆): `t`에 키프레임이 있으면 지우고(마지막이면 그 값으로 고정), 없으면 그 시각의 값으로
    /// 더한다.
    pub fn toggle_key(&mut self, p: Param, t: i64, canvas: (u32, u32)) {
        let now = self.evaluated(t).get(p, canvas);
        let keys = self.keys.entry(p).or_default();
        match keys.binary_search_by_key(&t, |k| k.at) {
            Ok(i) => {
                let removed = keys.remove(i);
                if keys.is_empty() {
                    self.keys.remove(&p);
                    self.put(p, &removed.value);
                }
            }
            Err(i) => {
                if let Some(v) = now {
                    let was_static = keys.is_empty();
                    keys.insert(i, Key::new(t, v.clone(), Interp::Linear));
                    if was_static {
                        self.put(p, &v);
                    }
                }
            }
        }
    }

    /// `t`보다 앞·뒤의 가장 가까운 키프레임 시각.
    pub fn neighbour_key(&self, p: Param, t: i64, next: bool) -> Option<i64> {
        let keys = self.keys.get(&p)?;
        if next {
            keys.iter().map(|k| k.at).find(|&a| a > t)
        } else {
            keys.iter().map(|k| k.at).rev().find(|&a| a < t)
        }
    }

    /// 화면에서 바꾼 것(`before` → `after`, 둘 다 `t`에서 본 모습)을 이 레이어에 옮긴다: 키프레임이 있는 값은
    /// `t`의 키프레임으로, 없는 값은 고정 값으로, 키프레임을 둘 수 없는 것(글꼴, 켜기·끄기, 고르기…)은 그대로.
    pub fn rebase(&self, before: &GraphicLayer, after: &GraphicLayer, t: i64, canvas: (u32, u32)) -> GraphicLayer {
        let mut out = after.clone();
        out.keys = self.keys.clone();
        out.uid = self.uid;
        for p in Param::ALL {
            let (b, a) = (before.get(p, canvas), after.get(p, canvas));
            if self.is_animated(p) {
                // 바꾸지 않은 값은 키프레임 그대로(고정 값은 원래 것).
                if let Some(orig) = self.get(p, canvas) {
                    out.put(p, &orig);
                }
                if a != b
                    && let Some(v) = a
                {
                    out.set_at(p, t, v);
                }
            } else if a == b
                && let Some(orig) = self.get(p, canvas)
                && p != Param::Position
            {
                out.put(p, &orig);
            }
        }
        if after.transform.position == before.transform.position {
            out.transform.position = self.transform.position;
        }
        // 글자별 스타일을 건드리지 않았으면 원래 것(그사이 바뀐 것을 덮지 않는다).
        if let (Content::Text(o), Some(b), Some(s)) = (&mut out.content, before.as_text(), self.as_text())
            && o.runs == b.runs
        {
            o.runs = s.runs.clone();
        }
        out
    }

    /// 글을 바꾼다: 글자별 스타일이 따라오고(바뀐 덩어리 앞 글자의 스타일), 글에 키프레임이 있으면 `t`의
    /// 키프레임을 바꾼다. 글자 레이어가 아니면 그대로.
    pub fn with_text(&self, text: &str, t: i64) -> GraphicLayer {
        let mut out = self.clone();
        let Content::Text(tl) = &mut out.content else {
            return out;
        };
        let old = value_at(self.keys.get(&Param::Text).map_or(&[][..], Vec::as_slice), t)
            .and_then(|v| match v {
                Value::Text(s) => Some(s),
                _ => None,
            })
            .unwrap_or_else(|| tl.text.clone());
        tl.runs = adjust_runs(&old, text, &tl.runs);
        out.set_at(Param::Text, t, Value::Text(text.to_string()));
        out
    }
}

// ------------------------------------------------------------------------------------ 글자별 스타일

/// 글자 범위의 스타일 덮어쓰기. 비어 있는 값은 레이어의 값을 쓴다.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct CharStyle {
    pub font: Option<String>,
    pub font_style: Option<String>,
    /// 0.1px.
    pub size: Option<i32>,
    pub fill: Option<Rgba>,
    pub stroke: Option<bool>,
    pub stroke_color: Option<Rgba>,
    pub stroke_width: Option<i32>,
    pub stroke_kind: Option<StrokeKind>,
    pub stroke2: Option<bool>,
    pub stroke2_color: Option<Rgba>,
    pub stroke2_width: Option<i32>,
    pub stroke2_kind: Option<StrokeKind>,
    pub faux_bold: Option<bool>,
    pub faux_italic: Option<bool>,
    pub underline: Option<bool>,
    pub strikethrough: Option<bool>,
    pub tracking: Option<i32>,
    pub baseline_shift: Option<i32>,
    pub caps: Option<crate::graphic::Caps>,
}

impl CharStyle {
    pub fn is_empty(&self) -> bool {
        *self == CharStyle::default()
    }

    /// `over`에 있는 값은 그것으로, 없는 값은 이것으로.
    pub fn merged(&self, over: &CharStyle) -> CharStyle {
        macro_rules! pick {
            ($($f:ident),*) => { CharStyle { $($f: over.$f.clone().or_else(|| self.$f.clone()),)* } };
        }
        pick!(
            font,
            font_style,
            size,
            fill,
            stroke,
            stroke_color,
            stroke_width,
            stroke_kind,
            stroke2,
            stroke2_color,
            stroke2_width,
            stroke2_kind,
            faux_bold,
            faux_italic,
            underline,
            strikethrough,
            tracking,
            baseline_shift,
            caps
        )
    }
}

/// 글자 범위 `[start, end)`(글자 수로 센다)의 스타일.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StyleRun {
    pub start: usize,
    pub end: usize,
    pub style: CharStyle,
}

/// 글자마다의 스타일(나중 범위가 이긴다).
fn expand(runs: &[StyleRun], n: usize) -> Vec<CharStyle> {
    let mut v = vec![CharStyle::default(); n];
    for r in runs {
        for s in &mut v[r.start.min(n)..r.end.min(n)] {
            *s = s.merged(&r.style);
        }
    }
    v
}

/// 글자마다의 스타일을 범위로 묶는다(빈 스타일은 빼고, 같은 스타일이 이어지면 합친다).
pub fn compress(v: &[CharStyle]) -> Vec<StyleRun> {
    let mut out: Vec<StyleRun> = Vec::new();
    for (i, s) in v.iter().enumerate() {
        if s.is_empty() {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.end == i && last.style == *s => last.end = i + 1,
            _ => out.push(StyleRun {
                start: i,
                end: i + 1,
                style: s.clone(),
            }),
        }
    }
    out
}

/// 글자 `i`의 스타일.
pub fn char_style_at(runs: &[StyleRun], i: usize) -> CharStyle {
    runs.iter()
        .filter(|r| r.start <= i && i < r.end)
        .fold(CharStyle::default(), |acc, r| acc.merged(&r.style))
}

/// 글자 `[a, b)`에 `style`의 값을 덮는다(다른 값은 그대로).
pub fn apply_char_style(runs: &[StyleRun], n: usize, a: usize, b: usize, style: &CharStyle) -> Vec<StyleRun> {
    let mut v = expand(runs, n);
    for s in &mut v[a.min(n)..b.min(n)] {
        *s = s.merged(style);
    }
    compress(&v)
}

/// 글자 `[a, b)`의 스타일을 모두 지운다.
pub fn clear_char_style(runs: &[StyleRun], n: usize, a: usize, b: usize) -> Vec<StyleRun> {
    let mut v = expand(runs, n);
    for s in &mut v[a.min(n)..b.min(n)] {
        *s = CharStyle::default();
    }
    compress(&v)
}

/// 글자 `[a, b)` 각각의 스타일.
pub fn range_styles(runs: &[StyleRun], n: usize, a: usize, b: usize) -> Vec<CharStyle> {
    if a >= b || a >= n {
        return Vec::new();
    }
    expand(runs, n)[a..b.min(n)].to_vec()
}

/// 글이 `old`에서 `new`로 바뀔 때 스타일 범위를 따라 옮긴다: 바뀐 것을 한 덩어리로 보고, 들어온 글자는 그 앞
/// 글자의 스타일(맨 앞이면 뒤 글자의 스타일)을 받는다.
pub fn adjust_runs(old: &str, new: &str, runs: &[StyleRun]) -> Vec<StyleRun> {
    if runs.is_empty() || old == new {
        return runs.to_vec();
    }
    let a: Vec<char> = old.chars().collect();
    let b: Vec<char> = new.chars().collect();
    let pre = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let max_suf = a.len().min(b.len()) - pre;
    let suf = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take(max_suf)
        .take_while(|(x, y)| x == y)
        .count();
    let v = expand(runs, a.len());
    let inserted = b.len() - pre - suf;
    let fill = if pre > 0 {
        v[pre - 1].clone()
    } else {
        v.get(a.len() - suf).cloned().unwrap_or_default()
    };
    let mut out = v[..pre].to_vec();
    out.extend(std::iter::repeat_n(fill, inserted));
    out.extend_from_slice(&v[a.len() - suf..]);
    compress(&out)
}

impl TextLayer {
    /// 글자 수.
    pub fn char_count(&self) -> usize {
        self.text.chars().count()
    }
}

// ------------------------------------------------------------------------------------ 위치 고정

/// 고정 대상.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PinTo {
    /// 비디오 프레임(캔버스).
    Frame,
    /// 같은 그래픽의 다른 레이어(번호).
    Layer(u64),
}

/// 위치 고정: 가장자리(왼쪽, 위, 오른쪽, 아래)마다 대상의 같은 가장자리와의 거리.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Pin {
    pub to: PinTo,
    pub edges: [bool; 4],
    /// 이 레이어의 가장자리 − 대상의 같은 가장자리(0.1px, 만들 때 잰 것).
    pub offsets: [i32; 4],
}

/// 고정을 풀 레이어 하나: 번호, 고정, 고정하지 않은 경계(캔버스 px), 크기가 바뀌는 도형인지.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PinNode {
    pub uid: u64,
    pub pin: Option<Pin>,
    pub bounds: [f32; 4],
    pub resizable: bool,
}

/// 고정을 따라 경계를 정한다(그리는 순서대로). 대상이 먼저 풀리고, 고리가 생기면 고리에서 처음 만난 레이어가
/// 제자리에 있고 나머지가 따라간다. 256단계보다 깊으면 거기서 멈춘다.
pub fn resolve_pins(nodes: &[PinNode], frame: [f32; 4]) -> Vec<[f32; 4]> {
    let mut done: Vec<Option<[f32; 4]>> = vec![None; nodes.len()];
    for i in 0..nodes.len() {
        if done[i].is_none() {
            let mut chain = Vec::new();
            let r = resolve_one(nodes, frame, i, &mut done, &mut chain);
            done[i] = Some(r);
        }
    }
    done.into_iter()
        .enumerate()
        .map(|(i, b)| b.unwrap_or(nodes[i].bounds))
        .collect()
}

fn resolve_one(
    nodes: &[PinNode],
    frame: [f32; 4],
    i: usize,
    done: &mut [Option<[f32; 4]>],
    chain: &mut Vec<usize>,
) -> [f32; 4] {
    if let Some(b) = done[i] {
        return b;
    }
    let node = nodes[i];
    let Some(pin) = node.pin.filter(|p| p.edges.iter().any(|e| *e)) else {
        return node.bounds;
    };
    let target = match pin.to {
        PinTo::Frame => Some(frame),
        PinTo::Layer(uid) => {
            let t = nodes.iter().position(|n| n.uid == uid && uid != 0).filter(|&t| t != i);
            match t {
                None => None,
                Some(t) if chain.contains(&t) || chain.len() >= 256 => Some(nodes[t].bounds),
                Some(t) => {
                    chain.push(i);
                    let r = resolve_one(nodes, frame, t, done, chain);
                    chain.pop();
                    if chain.len() < 256 {
                        done[t] = Some(r);
                    }
                    Some(r)
                }
            }
        }
    };
    match target {
        Some(t) => pinned_bounds(&node, &pin, t),
        None => node.bounds,
    }
}

/// 고정 하나를 대상 경계 `t`에 맞춘 경계.
fn pinned_bounds(node: &PinNode, pin: &Pin, t: [f32; 4]) -> [f32; 4] {
    let b = node.bounds;
    let o = pin.offsets.map(|v| v as f32 / 10.0);
    let axis = |lo: usize, hi: usize| -> (f32, f32) {
        let size = b[hi] - b[lo];
        match (pin.edges[lo], pin.edges[hi]) {
            (true, true) if node.resizable => (t[lo] + o[lo], t[hi] + o[hi]),
            (true, _) => {
                let l = t[lo] + o[lo];
                (l, l + size)
            }
            (false, true) => {
                let h = t[hi] + o[hi];
                (h - size, h)
            }
            (false, false) => (b[lo], b[hi]),
        }
    };
    let (x0, x1) = axis(0, 2);
    let (y0, y1) = axis(1, 3);
    [x0, y0, x1, y1]
}

// ------------------------------------------------------------------------------------ 시간과 롤

/// 롤·크롤의 방향.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RollMode {
    #[default]
    Off,
    /// 위로.
    Roll,
    /// 오른쪽에서 왼쪽으로.
    CrawlLeft,
    /// 왼쪽에서 오른쪽으로.
    CrawlRight,
}

/// 롤·크롤 설정(시간은 원본 틱).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Roll {
    pub mode: RollMode,
    /// 화면 밖에서 시작한다(롤은 아래, 왼쪽 크롤은 오른쪽, 오른쪽 크롤은 왼쪽).
    pub start_off: bool,
    /// 화면 밖으로 다 나간다(아니면 마지막 가장자리가 화면 가장자리에 닿을 때 멈춘다).
    pub end_off: bool,
    pub preroll: i64,
    pub ease_in: i64,
    pub ease_out: i64,
    pub postroll: i64,
}

/// 롤의 진행(0–1): 프리롤 동안 0, 천천히 들어가 일정한 빠르기로 가다 천천히 나오고, 포스트롤 동안 1.
pub fn roll_progress(r: &Roll, u: i64, d: i64) -> f64 {
    let ta = r.preroll.max(0) as f64;
    let tb = (d - r.postroll.max(0)) as f64;
    let total = tb - ta;
    let u = u as f64;
    if total <= 0.0 {
        return if u <= ta { 0.0 } else { 1.0 };
    }
    let tau = (u - ta).clamp(0.0, total);
    let ei = (r.ease_in.max(0) as f64).min(total);
    let eo = (r.ease_out.max(0) as f64).min(total - ei);
    let v = 1.0 / (total - ei / 2.0 - eo / 2.0);
    let s = if tau < ei {
        v * tau * tau / (2.0 * ei)
    } else if tau <= total - eo {
        v * (ei / 2.0 + tau - ei)
    } else {
        1.0 - v * (total - tau) * (total - tau) / (2.0 * eo)
    };
    s.clamp(0.0, 1.0)
}

/// 롤·크롤로 옮길 거리(캔버스 px): 내용 `[x0, y0, x1, y1]`, 캔버스 `(w, h)`.
pub fn roll_offset(r: &Roll, u: i64, d: i64, (w, h): (f32, f32), content: [f32; 4]) -> (f32, f32) {
    let p = roll_progress(r, u, d) as f32;
    let lerp = |from: f32, to: f32| from + (to - from) * p;
    let [x0, y0, x1, y1] = content;
    match r.mode {
        RollMode::Off => (0.0, 0.0),
        RollMode::Roll => {
            let from = if r.start_off { h - y0 } else { 0.0 };
            let to = if r.end_off { -y1 } else { (h - y1).min(0.0) };
            (0.0, lerp(from, to))
        }
        RollMode::CrawlLeft => {
            let from = if r.start_off { w - x0 } else { 0.0 };
            let to = if r.end_off { -x1 } else { (w - x1).min(0.0) };
            (lerp(from, to), 0.0)
        }
        RollMode::CrawlRight => {
            let from = if r.start_off { -x1 } else { 0.0 };
            let to = if r.end_off { w - x0 } else { (-x0).max(0.0) };
            (lerp(from, to), 0.0)
        }
    }
}

/// 반응형 디자인 - 시간: 인트로·아웃트로 길이와, 켤 때의 클립 시작(원본 시각)과 길이(틱).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct ResponsiveTime {
    pub intro: i64,
    pub outro: i64,
    pub design_in: i64,
    pub design_duration: i64,
}

impl ResponsiveTime {
    pub fn is_on(&self) -> bool {
        (self.intro > 0 || self.outro > 0) && self.design_duration > 0
    }

    /// 클립 안 시각 `u`(클립 길이 `d`)에서 레이어 키프레임을 읽을 원본 시각: 인트로·아웃트로는 그대로, 가운데는
    /// 늘이거나 줄인다.
    pub fn remap(&self, u: i64, d: i64) -> i64 {
        let (i, o, dd) = (self.intro.max(0), self.outro.max(0), self.design_duration);
        let local = if u < i {
            u
        } else if d - u <= o {
            dd - (d - u)
        } else {
            let (a, b, aa, bb) = (i, d - o, i, dd - o);
            if b <= a {
                aa
            } else {
                (i128::from(aa) + i128::from(u - a) * i128::from(bb - aa) / i128::from(b - a)) as i64
            }
        };
        self.design_in + local
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphic::{ShapeLayer, TextLayer};

    const S: i64 = crate::time::TICKS_PER_SECOND as i64;

    fn key(at: i64, v: i32, interp: Interp) -> Key {
        Key::new(at, Value::Num(v), interp)
    }

    #[test]
    fn keyframes_interpolate_hold_and_ease() {
        let keys = [key(0, 0, Interp::Linear), key(100, 1000, Interp::Linear)];
        assert_eq!(value_at(&keys, 50), Some(Value::Num(500)));
        assert_eq!(value_at(&keys, -5), Some(Value::Num(0)));
        assert_eq!(value_at(&keys, 500), Some(Value::Num(1000)));
        let held = [key(0, 0, Interp::Hold), key(100, 1000, Interp::Linear)];
        assert_eq!(value_at(&held, 99), Some(Value::Num(0)));
        // 베지어 둘(영향 1/3): 가운데는 절반, 처음은 느리다.
        let bez = [key(0, 0, Interp::Bezier), key(100, 1000, Interp::Bezier)];
        assert_eq!(value_at(&bez, 50), Some(Value::Num(500)));
        let Some(Value::Num(early)) = value_at(&bez, 10) else {
            panic!()
        };
        assert!(early < 60, "{early}");
        // 글은 다음 키프레임까지 그대로.
        let text = [
            Key::new(0, Value::Text("A".into()), Interp::Linear),
            Key::new(100, Value::Text("B".into()), Interp::Linear),
        ];
        assert_eq!(value_at(&text, 50), Some(Value::Text("A".into())));
        // 색은 sRGB 그대로 섞는다.
        let colour = [
            Key::new(0, Value::Color([0, 0, 0, 255]), Interp::Linear),
            Key::new(100, Value::Color([200, 100, 0, 255]), Interp::Linear),
        ];
        assert_eq!(value_at(&colour, 50), Some(Value::Color([100, 50, 0, 255])));
    }

    #[test]
    fn layers_animate_and_rebase_edits_onto_keyframes() {
        let mut l = GraphicLayer::shape(ShapeLayer::default());
        let canvas = (1920, 1080);
        l.toggle_animation(Param::Opacity, 0, canvas);
        l.set_at(Param::Opacity, 100, Value::Num(0));
        assert_eq!(l.evaluated(50).transform.opacity, 500);
        // 화면에서 50에서 본 불투명도를 바꾸면 50에 키프레임이 생긴다.
        let before = l.evaluated(50);
        let mut after = before.clone();
        after.transform.opacity = 800;
        after.transform.rotation = 450;
        let rebased = l.rebase(&before, &after, 50, canvas);
        assert_eq!(rebased.keys[&Param::Opacity].len(), 3);
        assert_eq!(rebased.evaluated(50).transform.opacity, 800);
        assert_eq!(rebased.transform.rotation, 450, "static values change");
        // 시계를 끄면 그 시각의 값으로 고정.
        let mut off = rebased.clone();
        off.toggle_animation(Param::Opacity, 100, canvas);
        assert!(!off.is_animated(Param::Opacity));
        assert_eq!(off.transform.opacity, 0);
        // ◆: 있으면 지우고 없으면 더한다.
        let mut k = l.clone();
        k.toggle_key(Param::Opacity, 30, canvas);
        assert_eq!(k.keys[&Param::Opacity].len(), 3);
        k.toggle_key(Param::Opacity, 30, canvas);
        assert_eq!(k.keys[&Param::Opacity].len(), 2);
        assert_eq!(k.neighbour_key(Param::Opacity, 50, true), Some(100));
    }

    #[test]
    fn character_styles_follow_text_edits() {
        let bold = CharStyle {
            faux_bold: Some(true),
            ..CharStyle::default()
        };
        let red = CharStyle {
            fill: Some([255, 0, 0, 255]),
            ..CharStyle::default()
        };
        let runs = apply_char_style(&[], 10, 2, 6, &bold);
        let runs = apply_char_style(&runs, 10, 4, 8, &red);
        assert_eq!(runs.len(), 3);
        assert_eq!((runs[1].start, runs[1].end), (4, 6));
        assert_eq!(runs[1].style.faux_bold, Some(true));
        assert_eq!(runs[1].style.fill, Some([255, 0, 0, 255]));
        let cleared = clear_char_style(&runs, 10, 3, 7);
        assert_eq!(
            cleared.iter().map(|r| (r.start, r.end)).collect::<Vec<_>>(),
            [(2, 3), (7, 8)]
        );
        // 글이 바뀌면 따라간다.
        let w = apply_char_style(&[], 11, 6, 11, &bold);
        assert!(adjust_runs("Hello World", "Hello ", &w).is_empty());
        assert_eq!(adjust_runs("Hello World", "Oh, Hello World", &w)[0].start, 10);
        let grown = adjust_runs("Hello World", "Hello Wonderful World", &w);
        assert_eq!((grown[0].start, grown[0].end), (6, 21));
        // 글 레이어에서: 키프레임이 없으면 글만 바뀐다.
        let mut layer = GraphicLayer::text(TextLayer {
            text: "Hello World".into(),
            runs: w.clone(),
            ..TextLayer::default()
        });
        layer = layer.with_text("Hello Big World", 0);
        assert_eq!(layer.as_text().unwrap().runs[0].start, 10);
    }

    #[test]
    fn pins_follow_targets_and_shapes_resize() {
        let text = PinNode {
            uid: 1,
            pin: None,
            bounds: [100.0, 50.0, 600.0, 100.0],
            resizable: false,
        };
        let pin = Pin {
            to: PinTo::Layer(1),
            edges: [true; 4],
            offsets: [-100, -100, 100, 100],
        };
        let boxed = PinNode {
            uid: 2,
            pin: Some(pin),
            bounds: [90.0, 40.0, 310.0, 110.0],
            resizable: true,
        };
        let frame = [0.0, 0.0, 1920.0, 1080.0];
        let out = resolve_pins(&[text, boxed], frame);
        assert_eq!(out[1], [90.0, 40.0, 610.0, 110.0]);
        // 글 레이어는 크기가 바뀌지 않고 왼쪽·위를 따라간다.
        let moved = resolve_pins(
            &[
                text,
                PinNode {
                    resizable: false,
                    ..boxed
                },
            ],
            frame,
        );
        assert_eq!(moved[1], [90.0, 40.0, 310.0, 110.0]);
        // 프레임의 오른쪽·아래.
        let corner = PinNode {
            uid: 3,
            pin: Some(Pin {
                to: PinTo::Frame,
                edges: [false, false, true, true],
                offsets: [0, 0, -1000, -800],
            }),
            bounds: [1700.0, 900.0, 1820.0, 1000.0],
            resizable: false,
        };
        assert_eq!(
            resolve_pins(&[corner], [0.0, 0.0, 1280.0, 720.0])[0],
            [1060.0, 540.0, 1180.0, 640.0]
        );
        // 고리는 멈춘다.
        let a = PinNode {
            uid: 1,
            pin: Some(Pin {
                to: PinTo::Layer(2),
                ..pin
            }),
            ..text
        };
        let b = PinNode {
            uid: 2,
            pin: Some(Pin {
                to: PinTo::Layer(1),
                ..pin
            }),
            ..boxed
        };
        assert_eq!(resolve_pins(&[a, b], frame).len(), 2);
    }

    #[test]
    fn roll_and_responsive_time_follow_filmcraft() {
        let mut r = Roll {
            mode: RollMode::Roll,
            ..Roll::default()
        };
        assert!((roll_progress(&r, S * 25 / 10, S * 10) - 0.25).abs() < 1e-9);
        r.preroll = 2 * S;
        r.postroll = 2 * S;
        r.ease_in = 2 * S;
        r.ease_out = 2 * S;
        assert!((roll_progress(&r, 3 * S, 10 * S) - 0.0625).abs() < 1e-9);
        assert!((roll_progress(&r, 5 * S, 10 * S) - 0.5).abs() < 1e-9);
        assert!((roll_progress(&r, 7 * S, 10 * S) - 0.9375).abs() < 1e-9);
        let roll = Roll {
            mode: RollMode::Roll,
            start_off: true,
            end_off: true,
            ..Roll::default()
        };
        let content = [200.0, 100.0, 1700.0, 2500.0];
        assert_eq!(roll_offset(&roll, 0, 4 * S, (1920.0, 1080.0), content), (0.0, 980.0));
        assert_eq!(
            roll_offset(&roll, 2 * S, 4 * S, (1920.0, 1080.0), content),
            (0.0, -760.0)
        );
        let crawl = Roll {
            mode: RollMode::CrawlLeft,
            ..roll
        };
        assert_eq!(
            roll_offset(&crawl, 0, 4 * S, (1920.0, 1080.0), [50.0, 900.0, 4050.0, 980.0]),
            (1870.0, 0.0)
        );
        // 인트로·아웃트로 1초, 5초로 만든 것을 9초로 늘이면 가운데가 늘어난다.
        let rt = ResponsiveTime {
            intro: S,
            outro: S,
            design_in: 0,
            design_duration: 5 * S,
        };
        assert_eq!(rt.remap(S / 2, 9 * S), S / 2);
        assert_eq!(rt.remap(S * 85 / 10, 9 * S), S * 45 / 10);
        assert_eq!(rt.remap(S * 45 / 10, 9 * S), S * 25 / 10);
        assert_eq!(rt.remap(S * 225 / 100, 3 * S), S * 425 / 100);
    }
}
