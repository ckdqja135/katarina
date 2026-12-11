//! 그래픽 템플릿(FilmCraft `crates/project/src/gtemplate.rs`): 다시 쓰는 그래픽(레이어, 롤·반응형 디자인 - 시간,
//! 길이)과 그 안에서 고칠 수 있게 내놓은 속성(컨트롤). 내장 템플릿 8개와 사용자 템플릿 파일(`.kgt`)이 있다.
//!
//! 파일은 UTF-8 JSON 하나다(맨 앞 BOM은 건너뛴다):
//!
//! ```text
//! { "format": "katarina.graphicsTemplate", "version": 1,
//!   "id": "user:my-title", "name": "내 제목", "category": "내 템플릿", "description": "", …,
//!   "canvas": [1920, 1080], "duration": <틱>,
//!   "layers": [<그래픽 레이어>…], "roll": {…}, "time": {…},
//!   "controls": [{ "id": "title", "name": "제목", "kind": "text", "layer": <uid>, "param": "text" }…] }
//! ```
//!
//! 놓을 때는 시퀀스 화면에 맞춘다(비율을 지키고 가운데로): 위치·배율·고정 간격만 바꾸고 글자 크기 같은 나머지는
//! 배율로 따라간다.

use katarina_i18n::{t, t_dyn, tc, tf, tn};
use serde::{Deserialize, Serialize};

use crate::graphic::{Content, Graphic, GraphicLayer, Rgba, ShapeKind, ShapeLayer, TextAlign, TextLayer};
use crate::graphic_design::{Param, Pin, PinTo, ResponsiveTime, Roll, RollMode, Value, adjust_runs};
use crate::time::TICKS_PER_SECOND;

/// 템플릿 파일의 확장자.
pub const EXTENSION: &str = "kgt";
/// 템플릿 파일의 `format`.
pub const FORMAT: &str = "katarina.graphicsTemplate";
/// 이 판이 읽고 쓰는 형식 버전.
pub const VERSION: u32 = 1;
/// 사용자 템플릿의 기본 범주.
pub const MY_TEMPLATES: &str = tn!("내 템플릿");

/// 컨트롤의 모양.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ControlKind {
    Text,
    Color,
    Slider,
    Checkbox,
    Font,
    Position,
}

/// 템플릿에서 고칠 수 있게 내놓은 속성 하나: 레이어(uid)의 매개변수(`param`, `"font"`, `"enabled"`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TemplateControl {
    /// 템플릿 안에서 하나뿐인 이름표(`[a-z0-9_-]`).
    pub id: String,
    /// 보이는 이름.
    pub name: String,
    pub kind: ControlKind,
    /// 레이어 번호(uid).
    pub layer: u64,
    /// 매개변수 이름(아래 [`param_of`]), `"font"`(글꼴·스타일) 또는 `"enabled"`(보이기).
    pub param: String,
    /// 슬라이더 범위(보이는 단위).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<i32>,
}

/// 놓은 템플릿: 그래픽 클립이 어느 템플릿에서 왔고 무엇을 고칠 수 있는지.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TemplateLink {
    pub id: String,
    pub name: String,
    pub controls: Vec<TemplateControl>,
}

/// 그래픽 템플릿.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphicTemplate {
    pub format: String,
    pub version: u32,
    /// `builtin:<이름표>` 또는 `user:<이름표>`.
    pub id: String,
    pub name: String,
    pub category: String,
    pub description: String,
    pub author: String,
    pub license: String,
    pub tags: Vec<String>,
    /// 만든 화면 크기.
    pub canvas: (u32, u32),
    /// 놓을 때의 길이(틱).
    pub duration: i64,
    /// 뒤에서 앞으로.
    pub layers: Vec<GraphicLayer>,
    pub roll: Roll,
    pub time: ResponsiveTime,
    pub controls: Vec<TemplateControl>,
}

impl Default for GraphicTemplate {
    fn default() -> Self {
        Self {
            format: FORMAT.into(),
            version: VERSION,
            id: String::new(),
            name: String::new(),
            category: t_dyn(MY_TEMPLATES).into(),
            description: String::new(),
            author: String::new(),
            license: String::new(),
            tags: Vec::new(),
            canvas: (1920, 1080),
            duration: 5 * TICKS_PER_SECOND as i64,
            layers: Vec::new(),
            roll: Roll::default(),
            time: ResponsiveTime::default(),
            controls: Vec::new(),
        }
    }
}

/// 컨트롤이 바꾸는 값.
#[derive(Clone, Debug, PartialEq)]
pub enum ControlValue {
    Text(String),
    Color(Rgba),
    /// 보이는 단위(px, %, °).
    Number(f64),
    Bool(bool),
    Font {
        family: String,
        style: String,
    },
    Point(f64, f64),
}

/// 매개변수 이름 → 매개변수. `size`는 글자 레이어면 글꼴 크기, 도형이면 크기다.
pub fn param_of(name: &str, layer: &GraphicLayer) -> Option<Param> {
    Some(match name {
        "text" => Param::Text,
        "size" if layer.as_text().is_some() => Param::FontSize,
        "size" => Param::ShapeSize,
        "tracking" => Param::Tracking,
        "leading" => Param::Leading,
        "baseline_shift" => Param::BaselineShift,
        "box_width" => Param::BoxWidth,
        "box_height" => Param::BoxHeight,
        "sides" => Param::Sides,
        "corner_radius" => Param::CornerRadius,
        "fill_color" => Param::FillColor,
        "gradient_start" => Param::GradientStart,
        "gradient_end" => Param::GradientEnd,
        "gradient_angle" => Param::GradientAngle,
        "stroke_color" => Param::StrokeColor,
        "stroke_width" => Param::StrokeWidth,
        "stroke2_color" => Param::Stroke2Color,
        "stroke2_width" => Param::Stroke2Width,
        "background_color" => Param::BackgroundColor,
        "background_opacity" => Param::BackgroundOpacity,
        "background_size" => Param::BackgroundSize,
        "background_radius" => Param::BackgroundRadius,
        "shadow_color" => Param::ShadowColor,
        "shadow_opacity" => Param::ShadowOpacity,
        "shadow_angle" => Param::ShadowAngle,
        "shadow_distance" => Param::ShadowDistance,
        "shadow_size" => Param::ShadowSize,
        "shadow_blur" => Param::ShadowBlur,
        "position" => Param::Position,
        "anchor" => Param::Anchor,
        "scale" => Param::Scale,
        "scale_width" => Param::ScaleWidth,
        "rotation" => Param::Rotation,
        "opacity" => Param::Opacity,
        _ => return None,
    })
}

/// 매개변수에 맞는 컨트롤 모양(FilmCraft `for_param`).
pub fn kind_for(param: &str) -> ControlKind {
    match param {
        "text" | "name" => ControlKind::Text,
        "font" | "font_style" => ControlKind::Font,
        "position" | "anchor" => ControlKind::Position,
        "enabled" => ControlKind::Checkbox,
        p if p.ends_with("_color") || p.ends_with("_start") || p.ends_with("_end") => ControlKind::Color,
        _ => ControlKind::Slider,
    }
}

/// 내보내기 슬라이더의 기본 범위(FilmCraft의 끌기 범위).
pub fn soft_range(param: &str) -> (i32, i32) {
    match param {
        "size" => (6, 400),
        "tracking" => (-200, 1000),
        "leading" | "baseline_shift" => (-200, 200),
        "rotation" | "gradient_angle" | "shadow_angle" => (-360, 360),
        "sides" => (3, 64),
        "scale" | "scale_width" => (0, 400),
        _ => (0, 100),
    }
}

impl TemplateControl {
    /// 레이어(재생 헤드에서 본 모습)의 지금 값. 레이어에 없는 매개변수면 `None`.
    pub fn get(&self, layer: &GraphicLayer, canvas: (u32, u32)) -> Option<ControlValue> {
        match self.param.as_str() {
            "enabled" => return Some(ControlValue::Bool(layer.enabled)),
            "font" => {
                let t = layer.as_text()?;
                return Some(ControlValue::Font {
                    family: t.font.clone(),
                    style: t.font_style.clone(),
                });
            }
            _ => {}
        }
        Some(match layer.get(param_of(&self.param, layer)?, canvas)? {
            Value::Text(s) => ControlValue::Text(s),
            Value::Color(c) => ControlValue::Color(c),
            Value::Num(n) => ControlValue::Number(f64::from(n) / 10.0),
            Value::Point(x, y) => ControlValue::Point(f64::from(x) / 10.0, f64::from(y) / 10.0),
        })
    }

    /// 레이어(재생 헤드에서 본 모습)에 값을 넣은 것. 슬라이더는 범위 안으로, 글을 바꾸면 글자별 스타일이
    /// 따라온다. 맞지 않는 값이면 `None`.
    pub fn set(&self, layer: &GraphicLayer, value: &ControlValue) -> Option<GraphicLayer> {
        let mut out = layer.clone();
        match (self.param.as_str(), value) {
            ("enabled", ControlValue::Bool(on)) => out.enabled = *on,
            ("font", ControlValue::Font { family, style }) => {
                let Content::Text(t) = &mut out.content else {
                    return None;
                };
                t.font = family.clone();
                if !style.is_empty() {
                    t.font_style = style.clone();
                }
            }
            (name, value) => {
                let p = param_of(name, layer)?;
                let tenths = |v: f64| (v * 10.0).round() as i32;
                let v = match value {
                    ControlValue::Text(s) => {
                        if let Content::Text(t) = &mut out.content {
                            t.runs = adjust_runs(&t.text, s, &t.runs);
                        }
                        Value::Text(s.clone())
                    }
                    ControlValue::Color(c) => Value::Color(*c),
                    ControlValue::Number(n) => {
                        let lo = self.min.map_or(f64::NEG_INFINITY, f64::from);
                        let hi = self.max.map_or(f64::INFINITY, f64::from);
                        Value::Num(tenths(n.clamp(lo, hi.max(lo))))
                    }
                    ControlValue::Point(x, y) => Value::Point(tenths(*x), tenths(*y)),
                    ControlValue::Bool(_) | ControlValue::Font { .. } => return None,
                };
                if !matches!(
                    (&v, layer.get(p, (0, 0))?),
                    (Value::Text(_), Value::Text(_))
                        | (Value::Color(_), Value::Color(_))
                        | (Value::Num(_), Value::Num(_))
                        | (Value::Point(..), Value::Point(..))
                ) {
                    return None;
                }
                out.put(p, &v);
            }
        }
        Some(out)
    }
}

/// 이름표: 소문자, 글자·숫자는 남기고 나머지가 이어진 곳은 `-` 하나로(앞뒤 `-`는 뺀다). 비면 `template`.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.push(c);
        } else {
            dash = true;
        }
    }
    if out.is_empty() { "template".into() } else { out }
}

/// 파일을 읽을 때의 잘못.
fn not_ours(why: impl std::fmt::Display) -> String {
    tf!("Katarina 그래픽 템플릿이 아닙니다: {why}", why)
}

fn invalid(why: impl std::fmt::Display) -> String {
    tf!("잘못된 그래픽 템플릿: {why}", why)
}

impl GraphicTemplate {
    /// 파일 내용을 읽고 검사한다.
    pub fn from_bytes(bytes: &[u8]) -> Result<GraphicTemplate, String> {
        if bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06") {
            return Err(t!(
                "이 파일은 ZIP 압축 파일입니다(Adobe .mogrt 같은 다른 앱의 패키지?). Katarina는 다른 앱의 \
                        모션 그래픽 템플릿은 읽지 않고 자기 그래픽 템플릿(.kgt)만 읽습니다."
            )
            .into());
        }
        let text = std::str::from_utf8(bytes).map_err(|_| not_ours(t!("UTF-8 글이 아닙니다")))?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let value: serde_json::Value = serde_json::from_str(text).map_err(not_ours)?;
        if value.get("format").and_then(|f| f.as_str()) != Some(FORMAT) {
            return Err(not_ours(tf!("format이 \"{format}\"가 아닙니다", format = FORMAT)));
        }
        match value.get("version").and_then(serde_json::Value::as_u64) {
            None | Some(0) => return Err(invalid(t!("version이 없습니다"))),
            Some(v) if v > u64::from(VERSION) => {
                return Err(tf!(
                    "더 새로운 Katarina가 만든 그래픽 템플릿입니다(형식 버전 {v}, 이 판은 {version}까지 읽습니다)",
                    v,
                    version = VERSION
                ));
            }
            Some(_) => {}
        }
        let template: GraphicTemplate = serde_json::from_value(value).map_err(invalid)?;
        template.validate()?;
        Ok(template)
    }

    /// 파일 내용(보기 좋게 들여 쓴 JSON).
    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).expect("a template serialises")
    }

    /// 쓸 수 있는 템플릿인지 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err(invalid(t!("이름이 없습니다")));
        }
        if self.layers.is_empty() {
            return Err(invalid(t!("레이어가 없습니다")));
        }
        let (w, h) = self.canvas;
        if !(1..=16384).contains(&w) || !(1..=16384).contains(&h) {
            return Err(invalid(tf!("화면 크기가 잘못되었습니다 [{w}, {h}]", w, h)));
        }
        for (i, l) in self.layers.iter().enumerate() {
            if l.uid == 0 || self.layers.iter().filter(|o| o.uid == l.uid).count() > 1 {
                return Err(invalid(tf!("레이어 {i}의 번호(uid)가 하나뿐이 아닙니다", i)));
            }
        }
        for (i, c) in self.controls.iter().enumerate() {
            if c.id.is_empty() || self.controls[..i].iter().any(|o| o.id == c.id) {
                return Err(invalid(tf!(
                    "속성 `{name}`의 이름표가 하나뿐이 아닙니다",
                    name = c.name
                )));
            }
            let Some(layer) = self.layers.iter().find(|l| l.uid == c.layer) else {
                return Err(invalid(tf!("속성 `{name}`의 레이어가 없습니다", name = c.name)));
            };
            let known = match c.param.as_str() {
                "enabled" => true,
                "font" => layer.as_text().is_some(),
                p => param_of(p, layer).is_some_and(|p| layer.get(p, self.canvas).is_some()),
            };
            if !known {
                return Err(invalid(tf!(
                    "속성 `{name}`: 레이어에 `{param}` 매개변수가 없습니다",
                    name = c.name,
                    param = c.param
                )));
            }
        }
        Ok(())
    }

    /// `w × h` 시퀀스에 맞춘 그래픽(비율을 지키고 가운데로): 위치(고정 값과 키프레임)는 `p·s + off`, 배율과 너비
    /// 배율은 `× s`, 고정 간격은 `× s`. 나머지는 그대로(배율로 따라간다). 템플릿 연결이 붙는다.
    pub fn instantiate(&self, w: u32, h: u32) -> Graphic {
        let (tw, th) = (f64::from(self.canvas.0.max(1)), f64::from(self.canvas.1.max(1)));
        let (fw, fh) = (f64::from(w), f64::from(h));
        let s = (fw / tw).min(fh / th);
        let off = ((fw - tw * s) / 2.0, (fh - th * s) / 2.0);
        let mut layers = self.layers.clone();
        if (s - 1.0).abs() > 1e-9 || off.0.abs() > 1e-9 || off.1.abs() > 1e-9 {
            let place = |x: i32, y: i32| {
                (
                    (f64::from(x) * s + off.0 * 10.0).round() as i32,
                    (f64::from(y) * s + off.1 * 10.0).round() as i32,
                )
            };
            let scale = |v: i32| (f64::from(v) * s).round() as i32;
            for l in &mut layers {
                if let Some((x, y)) = l.transform.position {
                    l.transform.position = Some(place(x, y));
                }
                l.transform.scale = scale(l.transform.scale);
                l.transform.scale_width = scale(l.transform.scale_width);
                for (p, keys) in &mut l.keys {
                    for k in keys {
                        k.value = match (p, &k.value) {
                            (Param::Position, Value::Point(x, y)) => {
                                let (x, y) = place(*x, *y);
                                Value::Point(x, y)
                            }
                            (Param::Scale | Param::ScaleWidth, Value::Num(n)) => Value::Num(scale(*n)),
                            (_, v) => v.clone(),
                        };
                    }
                }
                if let Some(pin) = &mut l.pin {
                    pin.offsets = pin.offsets.map(scale);
                }
            }
        }
        let mut g = Graphic::new(w, h, layers);
        g.roll = self.roll;
        g.time = self.time;
        g.template = Some(TemplateLink {
            id: self.id.clone(),
            name: self.name.clone(),
            controls: self.controls.clone(),
        });
        g
    }

    /// 템플릿의 길이를 프레임으로(가장 가까운 프레임, 1프레임 이상).
    pub fn frames(&self, rate: crate::time::FrameRate) -> i64 {
        let half = rate.frame_to_tick(1).0 / 2;
        rate.tick_to_frame(crate::time::Tick(self.duration + half)).max(1)
    }
}

// ------------------------------------------------------------------------------------ 내장 템플릿

fn hex(rgb: u32) -> Rgba {
    [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255]
}

fn tenths(v: f64) -> i32 {
    (v * 10.0).round() as i32
}

/// 내장 템플릿의 글자 레이어: Inter, 왼쪽 정렬 점 텍스트, 흰 칠.
fn text(uid: u64, name: &str, s: &str, pos: (f64, f64), size: f64, style: &str) -> GraphicLayer {
    let mut l = GraphicLayer::text(TextLayer {
        text: s.into(),
        font: "Inter".into(),
        font_style: style.into(),
        size: tenths(size),
        ..TextLayer::default()
    });
    l.uid = uid;
    l.name = name.into();
    l.transform.position = Some((tenths(pos.0), tenths(pos.1)));
    l
}

/// 내장 템플릿의 도형 레이어: `pos`가 가운데.
fn shape(uid: u64, name: &str, kind: ShapeKind, pos: (f64, f64), size: (f64, f64), colour: u32) -> GraphicLayer {
    let mut l = GraphicLayer::shape(ShapeLayer {
        shape: kind,
        size: (tenths(size.0), tenths(size.1)),
        ..ShapeLayer::default()
    });
    l.uid = uid;
    l.name = name.into();
    l.look.fill_color = hex(colour);
    l.transform.position = Some((tenths(pos.0), tenths(pos.1)));
    l
}

fn pin_to(uid: u64, edges: [bool; 4], offsets: [f64; 4]) -> Option<Pin> {
    Some(Pin {
        to: PinTo::Layer(uid),
        edges,
        offsets: offsets.map(tenths),
    })
}

fn control(id: &str, name: &str, layer: u64, param: &str) -> TemplateControl {
    TemplateControl {
        id: id.into(),
        name: name.into(),
        kind: kind_for(param),
        layer,
        param: param.into(),
        min: None,
        max: None,
    }
}

fn slider(id: &str, name: &str, layer: u64, param: &str, min: i32, max: i32) -> TemplateControl {
    TemplateControl {
        min: Some(min),
        max: Some(max),
        ..control(id, name, layer, param)
    }
}

fn shadow(l: &mut GraphicLayer, distance: f64, blur: f64, opacity: f64) {
    l.look.shadow = true;
    l.look.shadow_distance = tenths(distance);
    l.look.shadow_blur = tenths(blur);
    l.look.shadow_opacity = tenths(opacity);
}

fn background(l: &mut GraphicLayer, colour: u32, opacity: f64, size: f64, radius: f64) {
    l.look.background = true;
    l.look.background_color = hex(colour);
    l.look.background_opacity = tenths(opacity);
    l.look.background_size = tenths(size);
    l.look.background_radius = tenths(radius);
}

fn set_text(l: &mut GraphicLayer, f: impl FnOnce(&mut TextLayer)) {
    if let Content::Text(t) = &mut l.content {
        f(t);
    }
}

#[allow(clippy::too_many_arguments)]
fn builtin(
    key: &str,
    name: &str,
    category: &str,
    description: &str,
    seconds: i64,
    layers: Vec<GraphicLayer>,
    roll: Roll,
    controls: Vec<TemplateControl>,
) -> GraphicTemplate {
    GraphicTemplate {
        id: format!("builtin:{key}"),
        name: name.into(),
        category: category.into(),
        description: description.into(),
        author: "Katarina contributors".into(),
        license: "MIT OR Apache-2.0".into(),
        tags: vec![category.to_lowercase()],
        duration: seconds * TICKS_PER_SECOND as i64,
        layers,
        roll,
        controls,
        ..GraphicTemplate::default()
    }
}

/// 내장 템플릿 8개(FilmCraft와 같은 디자인), 이 순서로.
pub fn builtins() -> Vec<GraphicTemplate> {
    let (lower, titles, ending, callouts) = (
        t!("하단 자막"),
        tc!("category", "제목"),
        t!("엔딩 크레딧"),
        t!("콜아웃"),
    );
    let mut out = Vec::new();

    // 1. 하단 자막 – 판: 이름에 따라 넓어지는 판.
    let mut slab = shape(
        1,
        tc!("template", "판"),
        ShapeKind::Rectangle,
        (400.0, 900.0),
        (560.0, 150.0),
        0x1d4ed8,
    );
    slab.transform.opacity = tenths(92.0);
    slab.pin = pin_to(2, [true, false, true, false], [-40.0, 0.0, 48.0, 0.0]);
    let mut accent = shape(
        4,
        tc!("template", "강조"),
        ShapeKind::Rectangle,
        (130.0, 900.0),
        (12.0, 150.0),
        0xfacc15,
    );
    accent.pin = pin_to(1, [true, false, false, false], [-12.0, 0.0, 0.0, 0.0]);
    let name = text(2, t!("이름"), "Alex Morgan", (160.0, 895.0), 62.0, "SemiBold");
    let mut role = text(3, t!("직함"), "Field Producer", (162.0, 950.0), 36.0, "Regular");
    role.look.fill_color = hex(0xdbeafe);
    out.push(builtin(
        "lower-third-slab",
        t!("하단 자막 – 판"),
        lower,
        t!("이름에 따라 넓어지는 색상 판 위의 이름과 직함."),
        6,
        vec![slab, accent, name, role],
        Roll::default(),
        vec![
            control("name", t!("이름"), 2, "text"),
            control("role", t!("직함"), 3, "text"),
            control("slab_color", t!("판 색상"), 1, "fill_color"),
            control("accent_color", t!("강조 색상"), 4, "fill_color"),
            control("text_color", t!("이름 색상"), 2, "fill_color"),
            control("show_role", t!("직함 표시"), 3, "enabled"),
            control("font", t!("글꼴"), 2, "font"),
        ],
    ));

    // 2. 하단 자막 – 선: 이름 너비에 맞는 가는 선.
    let mut name = text(1, t!("이름"), "Sam Rivera", (140.0, 900.0), 58.0, "Bold");
    shadow(&mut name, 3.0, 12.0, 60.0);
    let mut rule = shape(
        2,
        tc!("template", "선"),
        ShapeKind::Rectangle,
        (300.0, 920.0),
        (320.0, 5.0),
        0x22d3ee,
    );
    rule.pin = pin_to(1, [true, false, true, false], [0.0; 4]);
    let mut role = text(3, t!("직함"), "Lead Engineer", (140.0, 966.0), 34.0, "Medium");
    set_text(&mut role, |t| t.tracking = tenths(40.0));
    shadow(&mut role, 3.0, 12.0, 60.0);
    out.push(builtin(
        "lower-third-rule",
        t!("하단 자막 – 선"),
        lower,
        t!("이름 너비에 항상 맞는 가는 선 위의 이름."),
        6,
        vec![name, rule, role],
        Roll::default(),
        vec![
            control("name", t!("이름"), 1, "text"),
            control("role", t!("직함"), 3, "text"),
            control("rule_color", tc!("template", "선 색상"), 2, "fill_color"),
            control("font", t!("글꼴"), 1, "font"),
            slider("name_size", t!("이름 크기"), 1, "size", 24, 140),
        ],
    ));

    // 3. 제목 – 가운데.
    let mut title = text(1, t!("제목"), "THE LONG WAY HOME", (960.0, 520.0), 112.0, "Bold");
    set_text(&mut title, |t| {
        t.align = TextAlign::Center;
        t.tracking = tenths(60.0);
    });
    let mut rule = shape(
        2,
        tc!("template", "선"),
        ShapeKind::Rectangle,
        (960.0, 556.0),
        (220.0, 4.0),
        0xf97316,
    );
    rule.transform.opacity = tenths(90.0);
    let mut subtitle = text(3, t!("부제"), "a story in three parts", (960.0, 628.0), 44.0, "Italic");
    set_text(&mut subtitle, |t| t.align = TextAlign::Center);
    subtitle.look.fill_color = hex(0xe5e7eb);
    out.push(builtin(
        "title-centered",
        t!("제목 – 가운데"),
        titles,
        t!("큰 가운데 제목, 강조선, 부제목."),
        5,
        vec![title, rule, subtitle],
        Roll::default(),
        vec![
            control("title", t!("제목"), 1, "text"),
            control("subtitle", t!("부제"), 3, "text"),
            slider("title_size", t!("제목 크기"), 1, "size", 40, 240),
            control("title_color", t!("제목 색상"), 1, "fill_color"),
            control("accent", t!("강조 색상"), 2, "fill_color"),
            control("font", t!("글꼴"), 1, "font"),
        ],
    ));

    // 4. 제목 – 상자.
    let mut title = text(1, t!("제목"), "Chapter One", (960.0, 560.0), 96.0, "SemiBold");
    set_text(&mut title, |t| t.align = TextAlign::Center);
    title.look.fill_color = hex(0x111827);
    background(&mut title, 0xfef3c7, 100.0, 36.0, 10.0);
    shadow(&mut title, 8.0, 30.0, 45.0);
    out.push(builtin(
        "title-boxed",
        t!("제목 – 상자"),
        titles,
        t!("부드러운 그림자가 있는 둥근 카드 위 제목."),
        5,
        vec![title],
        Roll::default(),
        vec![
            control("title", t!("제목"), 1, "text"),
            control("text_color", t!("텍스트 색상"), 1, "fill_color"),
            control("box_color", t!("상자 색상"), 1, "background_color"),
            slider("box_opacity", t!("상자 불투명도"), 1, "background_opacity", 0, 100),
            control("position", tc!("property", "위치"), 1, "position"),
        ],
    ));

    // 5. 엔딩 크레딧 – 롤.
    let mut heading = text(1, t!("머리글"), "CREDITS", (960.0, 160.0), 72.0, "Bold");
    set_text(&mut heading, |t| {
        t.align = TextAlign::Center;
        t.tracking = tenths(120.0);
    });
    let mut credits = text(
        2,
        t!("크레딧"),
        "Directed by\nJordan Lee\n\nWritten by\nPriya Natarajan\n\nEdited by\nMarco Bianchi\n\nMusic by\nHana \
         Kobayashi\n\nMade with Katarina",
        (960.0, 300.0),
        46.0,
        "Regular",
    );
    set_text(&mut credits, |t| {
        t.align = TextAlign::Center;
        t.leading = tenths(10.0);
    });
    let roll = Roll {
        mode: RollMode::Roll,
        start_off: true,
        end_off: true,
        ..Roll::default()
    };
    out.push(builtin(
        "end-credits-roll",
        t!("엔딩 크레딧 – 롤"),
        ending,
        t!("프레임 아래에서 올라와 위로 사라지는 가운데 크레딧."),
        12,
        vec![heading, credits],
        roll,
        vec![
            control("heading", t!("머리글"), 1, "text"),
            control("credits", t!("크레딧"), 2, "text"),
            control("font", t!("글꼴"), 2, "font"),
            control("color", t!("텍스트 색상"), 2, "fill_color"),
        ],
    ));

    // 6. 콜아웃 – 포인터: 레이블을 옮기면 포인터가 따라간다.
    let mut pointer = shape(
        2,
        t!("포인터"),
        ShapeKind::Ellipse,
        (1200.0, 470.0),
        (34.0, 34.0),
        0xdc2626,
    );
    pointer.look.stroke.on = true;
    pointer.look.stroke.color = hex(0xffffff);
    pointer.look.stroke.width = tenths(5.0);
    pointer.pin = pin_to(1, [true, true, false, false], [-60.0, 55.0, 0.0, 0.0]);
    let mut label = text(1, t!("레이블"), "Look here", (1260.0, 380.0), 48.0, "SemiBold");
    background(&mut label, 0xdc2626, 100.0, 18.0, 6.0);
    out.push(builtin(
        "callout-pointer",
        t!("콜아웃 – 포인터"),
        callouts,
        t!("둥근 포인터가 있는 상자 레이블. 레이블을 옮기면 포인터가 따라갑니다."),
        4,
        vec![pointer, label],
        Roll::default(),
        vec![
            control("label", t!("레이블"), 1, "text"),
            control("color", t!("색상"), 1, "background_color"),
            control("pointer", t!("포인터 색상"), 2, "fill_color"),
            control("position", tc!("property", "위치"), 1, "position"),
        ],
    ));

    // 7. 콜아웃 – 태그: 글에 맞는 둥근 태그.
    let mut tag = shape(
        1,
        t!("태그"),
        ShapeKind::Rectangle,
        (300.0, 140.0),
        (300.0, 70.0),
        0x0f172a,
    );
    if let Content::Shape(s) = &mut tag.content {
        s.corner_radius = tenths(35.0);
    }
    tag.transform.opacity = tenths(88.0);
    tag.pin = pin_to(2, [true; 4], [-70.0, -18.0, 30.0, 18.0]);
    let mut dot = shape(
        3,
        tc!("template", "점"),
        ShapeKind::Ellipse,
        (190.0, 140.0),
        (22.0, 22.0),
        0x22c55e,
    );
    dot.pin = pin_to(2, [true, false, false, false], [-44.0, 0.0, 0.0, 0.0]);
    let mut live = text(2, t!("텍스트"), "LIVE", (220.0, 155.0), 40.0, "Bold");
    set_text(&mut live, |t| t.tracking = tenths(80.0));
    out.push(builtin(
        "callout-tag",
        t!("콜아웃 – 태그"),
        callouts,
        t!("텍스트에 맞는 둥근 태그와 상태 점."),
        4,
        vec![tag, dot, live],
        Roll::default(),
        vec![
            control("text", t!("텍스트"), 2, "text"),
            control("tag_color", t!("태그 색상"), 1, "fill_color"),
            control("dot_color", t!("점 색상"), 3, "fill_color"),
            control("show_dot", t!("점 표시"), 3, "enabled"),
        ],
    ));

    // 8. 티커 – 크롤.
    let mut ticker = text(
        1,
        t!("티커"),
        "Breaking: the river festival moves to Saturday  •  Roads close at 6 pm  •  Shuttle buses run every 15 \
         minutes",
        (40.0, 1010.0),
        44.0,
        "Medium",
    );
    background(&mut ticker, 0x111827, 85.0, 14.0, 0.0);
    let crawl = Roll {
        mode: RollMode::CrawlLeft,
        start_off: true,
        end_off: true,
        ..Roll::default()
    };
    out.push(builtin(
        "ticker-crawl",
        t!("티커 – 크롤"),
        lower,
        t!("오른쪽에서 흘러 들어와 왼쪽으로 사라지는 뉴스형 자막."),
        15,
        vec![ticker],
        crawl,
        vec![
            control("text", t!("텍스트"), 1, "text"),
            control("text_color", t!("텍스트 색상"), 1, "fill_color"),
            control("bar_color", t!("막대 색상"), 1, "background_color"),
        ],
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_keep_letters_and_digits() {
        assert_eq!(slug("My Lower Third!"), "my-lower-third");
        assert_eq!(slug("Écran Été"), "écran-été");
        assert_eq!(slug(" ../片头\\片尾! "), "片头-片尾");
        assert_eq!(slug("---"), "template");
        assert_eq!(slug("내 제목 2"), "내-제목-2");
    }

    #[test]
    fn builtins_are_valid_and_round_trip_through_a_file() {
        let all = builtins();
        assert_eq!(all.len(), 8);
        for t in &all {
            t.validate().unwrap_or_else(|e| panic!("{}: {e}", t.name));
            let back = GraphicTemplate::from_bytes(&t.to_bytes()).unwrap();
            assert_eq!(&back, t);
        }
    }

    #[test]
    fn bad_files_are_refused_with_a_reason() {
        let err = |b: &[u8]| GraphicTemplate::from_bytes(b).unwrap_err();
        assert!(err(b"PK\x03\x04rest").contains("ZIP"));
        assert!(err(&[0xff, 0xfe, 0x00]).contains("UTF-8"));
        assert!(err(b"{\"format\":\"other\"}").contains("format"));
        assert!(err(format!("{{\"format\":\"{FORMAT}\",\"version\":2}}").as_bytes()).contains("더 새로운"));
        assert!(err(format!("{{\"format\":\"{FORMAT}\"}}").as_bytes()).contains("version"));
        let mut t = builtins().remove(0);
        t.controls[0].layer = 99;
        assert!(t.validate().unwrap_err().contains("레이어가 없습니다"));
        // BOM은 건너뛴다.
        let mut bytes = "\u{feff}".as_bytes().to_vec();
        bytes.extend(builtins()[2].to_bytes());
        assert!(GraphicTemplate::from_bytes(&bytes).is_ok());
    }

    #[test]
    fn instantiating_fits_and_centres_the_design() {
        let title = &builtins()[2];
        // 960×540: 절반 크기.
        let g = title.instantiate(960, 540);
        assert_eq!(g.layers[0].transform.position, Some((4800, 2600)));
        assert_eq!(g.layers[0].transform.scale, 500);
        assert_eq!(g.template.as_ref().unwrap().controls.len(), 6);
        // 세로 화면: 너비에 맞추고 위아래 가운데.
        let g = title.instantiate(1080, 1920);
        let s = 1080.0 / 1920.0;
        let y = 520.0 * s + (1920.0 - 1080.0 * s) / 2.0;
        assert_eq!(
            g.layers[0].transform.position,
            Some((5400, (y * 10.0_f64).round() as i32))
        );
        // 고정 간격도 배율만큼.
        let slab = builtins()[0].instantiate(960, 540);
        assert_eq!(slab.layers[0].pin.unwrap().offsets, [-200, 0, 240, 0]);
        // 같은 크기면 그대로.
        let same = title.instantiate(1920, 1080);
        assert_eq!(same.layers, title.layers);
    }

    #[test]
    fn controls_read_and_write_layer_values() {
        let t = &builtins()[1];
        let g = t.instantiate(1920, 1080);
        let size = &t.controls[4];
        let name = &g.layers[0];
        assert_eq!(size.get(name, (1920, 1080)), Some(ControlValue::Number(58.0)));
        let bigger = size.set(name, &ControlValue::Number(500.0)).unwrap();
        assert_eq!(bigger.as_text().unwrap().size, 1400, "clamped to the slider's max");
        let renamed = t.controls[0].set(name, &ControlValue::Text("Kim".into())).unwrap();
        assert_eq!(renamed.as_text().unwrap().text, "Kim");
        let hidden = builtins()[0].controls[5]
            .set(&g.layers[2], &ControlValue::Bool(false))
            .unwrap();
        assert!(!hidden.enabled);
        let font = t.controls[3]
            .set(
                name,
                &ControlValue::Font {
                    family: "Noto Serif".into(),
                    style: String::new(),
                },
            )
            .unwrap();
        assert_eq!(font.as_text().unwrap().font, "Noto Serif");
        assert_eq!(font.as_text().unwrap().font_style, "Bold");
        assert!(t.controls[0].set(name, &ControlValue::Number(1.0)).is_none());
    }
}
