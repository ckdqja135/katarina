//! 그래픽 클립(타이틀): 글자 레이어와 도형 레이어. FilmCraft(`crates/project/src/graphic.rs`)·프리미어와 같다.
//!
//! 그래픽 클립은 비디오 트랙의 클립이고, 원본 대신 투명한 캔버스(만들 때의 시퀀스 프레임 크기)에 레이어를
//! 그린 그림을 쓴다. 레이어는 그리는 순서(처음 것이 맨 뒤)로 있고, 클립의 모션·불투명도·효과는 다 그린 그림에
//! 걸린다.
//!
//! - 클립의 원본 번호는 [`GRAPHIC_ASSET`]이다(프로젝트 패널에 보이지 않는 캔버스). 렌더 계획은 그래픽의 내용으로
//!   원본 번호와 그림 파일 이름을 정한다([`Graphic::source_id`], [`Graphic::file_name`]).
//! - 숫자는 소수 한 자리까지라 0.1 단위 정수로 둔다(크기 1000 = 100.0px). 색은 sRGB 스트레이트 RGBA 8비트다.
//!
//! 레이어 공간: 글자는 점 텍스트면 첫 기준선 위의 정렬점, 단락 텍스트(상자 너비 > 0)면 상자의 왼쪽 위가
//! 원점이다. 도형은 가운데가 원점이다. 레이어 → 캔버스 = `이동(위치) · 회전 · 비율 · 이동(−기준점)`이고 위치가
//! 없으면 캔버스 가운데다.

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::graphic_design::{Key, Param, Pin, ResponsiveTime, Roll, RollMode, StyleRun};
use crate::model::{AssetId, MediaAsset, MediaInfo, MediaKind, VideoStreamInfo};
use crate::time::FrameRate;

/// 그래픽 클립이 가리키는 원본 번호(캔버스).
pub const GRAPHIC_ASSET: AssetId = AssetId(u64::MAX);

/// sRGB 스트레이트 RGBA.
pub type Rgba = [u8; 4];

pub const WHITE: Rgba = [255, 255, 255, 255];
pub const BLACK: Rgba = [0, 0, 0, 255];
/// 새 도형의 칠(FilmCraft의 빨강 0.85, 0.2, 0.25).
pub const SHAPE_RED: Rgba = [217, 51, 64, 255];

/// 그래픽 클립의 내용.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Graphic {
    /// 캔버스 크기(만들 때의 시퀀스 프레임 크기).
    pub width: u32,
    pub height: u32,
    /// 그리는 순서(처음 것이 맨 뒤).
    pub layers: Vec<GraphicLayer>,
    /// 롤·크롤.
    #[serde(default, skip_serializing_if = "is_default")]
    pub roll: Roll,
    /// 반응형 디자인 - 시간(인트로·아웃트로).
    #[serde(default, skip_serializing_if = "is_default")]
    pub time: ResponsiveTime,
    /// 렌더 계획에서 이 그래픽이 놓인 클립(움직이는 그래픽만): 시간을 맞추는 데 쓴다.
    #[serde(skip)]
    pub placement: Option<Placement>,
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// 그래픽이 놓인 클립: 원본 시작과 클립이 쓰는 원본 길이(틱).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Placement {
    pub source_in: i64,
    pub length: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Caps {
    #[default]
    Normal,
    All,
    Small,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ShapeKind {
    #[default]
    Rectangle,
    Ellipse,
    Polygon,
    Path,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FillKind {
    #[default]
    Solid,
    LinearGradient,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StrokeKind {
    #[default]
    Outer,
    Center,
    Inner,
}

/// 글자 레이어.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct TextLayer {
    pub text: String,
    pub font: String,
    pub font_style: String,
    /// 0.1px.
    pub size: i32,
    pub align: TextAlign,
    /// 1/1000 em의 0.1.
    pub tracking: i32,
    pub kerning: bool,
    pub ligatures: bool,
    /// 0.1px.
    pub leading: i32,
    pub baseline_shift: i32,
    pub faux_bold: bool,
    pub faux_italic: bool,
    pub caps: Caps,
    pub underline: bool,
    pub strikethrough: bool,
    /// 0.1px. 0이면 점 텍스트.
    pub box_width: i32,
    /// 0.1px. 0이면 글자만큼.
    pub box_height: i32,
    pub vertical: bool,
    /// 글자별 스타일(글자 수로 센 범위).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<StyleRun>,
}

impl Default for TextLayer {
    fn default() -> Self {
        Self {
            text: String::new(),
            font: "Inter".into(),
            font_style: "Regular".into(),
            size: 1000,
            align: TextAlign::Left,
            tracking: 0,
            kerning: true,
            ligatures: true,
            leading: 0,
            baseline_shift: 0,
            faux_bold: false,
            faux_italic: false,
            caps: Caps::Normal,
            underline: false,
            strikethrough: false,
            box_width: 0,
            box_height: 0,
            vertical: false,
            runs: Vec::new(),
        }
    }
}

/// 도형 레이어.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct ShapeLayer {
    pub shape: ShapeKind,
    /// 0.1px.
    pub size: (i32, i32),
    /// 다각형 변 수(0.1 단위, 그릴 때 반올림해 3–64).
    pub sides: i32,
    /// 0.1px.
    pub corner_radius: i32,
    /// 패스의 점(0.1px, 레이어 공간).
    pub points: Vec<(i32, i32)>,
}

impl Default for ShapeLayer {
    fn default() -> Self {
        Self {
            shape: ShapeKind::Rectangle,
            size: (4000, 2000),
            sides: 60,
            corner_radius: 0,
            points: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Content {
    Text(TextLayer),
    Shape(ShapeLayer),
}

/// 선 하나.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct StrokeStyle {
    pub on: bool,
    pub color: Rgba,
    /// 0.1px.
    pub width: i32,
    pub kind: StrokeKind,
}

impl Default for StrokeStyle {
    fn default() -> Self {
        Self {
            on: false,
            color: BLACK,
            width: 40,
            kind: StrokeKind::Outer,
        }
    }
}

/// 모양(칠, 선, 배경, 그림자).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub fill: bool,
    pub fill_color: Rgba,
    pub fill_kind: FillKind,
    pub gradient_start: Rgba,
    pub gradient_end: Rgba,
    /// 0.1°.
    pub gradient_angle: i32,
    pub stroke: StrokeStyle,
    pub stroke2: StrokeStyle,
    pub background: bool,
    pub background_color: Rgba,
    /// 0.1 %.
    pub background_opacity: i32,
    /// 0.1px(글자 경계 둘레의 여백).
    pub background_size: i32,
    pub background_radius: i32,
    pub shadow: bool,
    pub shadow_color: Rgba,
    pub shadow_opacity: i32,
    /// 0.1°(135°면 오른쪽 아래).
    pub shadow_angle: i32,
    pub shadow_distance: i32,
    pub shadow_size: i32,
    pub shadow_blur: i32,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            fill: true,
            fill_color: WHITE,
            fill_kind: FillKind::Solid,
            gradient_start: WHITE,
            gradient_end: [38, 38, 38, 255],
            gradient_angle: 0,
            stroke: StrokeStyle::default(),
            stroke2: StrokeStyle {
                color: [255, 217, 51, 255],
                width: 100,
                ..StrokeStyle::default()
            },
            background: false,
            background_color: BLACK,
            background_opacity: 750,
            background_size: 120,
            background_radius: 0,
            shadow: false,
            shadow_color: BLACK,
            shadow_opacity: 750,
            shadow_angle: 1350,
            shadow_distance: 100,
            shadow_size: 0,
            shadow_blur: 400,
        }
    }
}

/// 레이어의 변형.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Transform {
    /// 캔버스 0.1px. `None`이면 캔버스 가운데.
    pub position: Option<(i32, i32)>,
    /// 레이어 0.1px.
    pub anchor: (i32, i32),
    /// 0.1 %.
    pub scale: i32,
    pub scale_width: i32,
    pub uniform_scale: bool,
    /// 0.1°, 화면에서 시계 방향.
    pub rotation: i32,
    /// 0.1 %.
    pub opacity: i32,
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            position: None,
            anchor: (0, 0),
            scale: 1000,
            scale_width: 1000,
            uniform_scale: true,
            rotation: 0,
            opacity: 1000,
        }
    }
}

/// 레이어 하나.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GraphicLayer {
    /// 클립 안에서 변하지 않는 번호(편집 중인 글자가 레이어를 따라간다).
    #[serde(default)]
    pub uid: u64,
    /// 눈(보이기).
    #[serde(default = "yes")]
    pub enabled: bool,
    /// 레이어 이름(비면 내용으로 짓는다).
    #[serde(default)]
    pub name: String,
    pub content: Content,
    #[serde(default)]
    pub look: Look,
    #[serde(default)]
    pub transform: Transform,
    /// 매개변수의 키프레임(원본 시각).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub keys: BTreeMap<Param, Vec<Key>>,
    /// 반응형 디자인 - 위치.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<Pin>,
}

fn yes() -> bool {
    true
}

impl GraphicLayer {
    /// 글자 레이어(흰 칠).
    pub fn text(text: TextLayer) -> GraphicLayer {
        GraphicLayer {
            uid: 0,
            enabled: true,
            name: String::new(),
            content: Content::Text(text),
            look: Look::default(),
            transform: Transform::default(),
            keys: BTreeMap::new(),
            pin: None,
        }
    }

    /// 도형 레이어(빨간 칠).
    pub fn shape(shape: ShapeLayer) -> GraphicLayer {
        GraphicLayer {
            uid: 0,
            enabled: true,
            name: String::new(),
            content: Content::Shape(shape),
            look: Look {
                fill_color: SHAPE_RED,
                ..Look::default()
            },
            transform: Transform::default(),
            keys: BTreeMap::new(),
            pin: None,
        }
    }

    pub fn as_text(&self) -> Option<&TextLayer> {
        match &self.content {
            Content::Text(t) => Some(t),
            Content::Shape(_) => None,
        }
    }

    pub fn as_shape(&self) -> Option<&ShapeLayer> {
        match &self.content {
            Content::Shape(s) => Some(s),
            Content::Text(_) => None,
        }
    }

    /// 보이는 이름: 레이어 이름, 없으면 글자의 첫 줄(40자까지, 비면 "텍스트"), 도형은 "모양 03"(번호는 1부터).
    pub fn display_name(&self, index: usize) -> String {
        if !self.name.is_empty() {
            return self.name.clone();
        }
        match &self.content {
            Content::Text(t) => {
                let first: String = t.text.lines().next().unwrap_or("").trim().chars().take(40).collect();
                if first.is_empty() { "텍스트".into() } else { first }
            }
            Content::Shape(_) => format!("모양 {:02}", index + 1),
        }
    }

    /// 모든 매개변수 재설정(FilmCraft와 같다): 이름·글자·도형 종류·크기·변 수·점·세로·상자 크기는 남기고
    /// 나머지는 기본값으로, 위치는 가운데, 기준점은 0.
    pub fn reset(&self) -> GraphicLayer {
        let content = match &self.content {
            Content::Text(t) => Content::Text(TextLayer {
                text: t.text.clone(),
                size: t.size,
                box_width: t.box_width,
                box_height: t.box_height,
                vertical: t.vertical,
                runs: t.runs.clone(),
                ..TextLayer::default()
            }),
            Content::Shape(s) => Content::Shape(ShapeLayer {
                shape: s.shape,
                size: s.size,
                sides: s.sides,
                points: s.points.clone(),
                ..ShapeLayer::default()
            }),
        };
        let fresh = match content {
            Content::Text(t) => GraphicLayer::text(t),
            Content::Shape(s) => GraphicLayer::shape(s),
        };
        // 남기는 매개변수의 키프레임만 남고 나머지는 고정된 기본값이 된다.
        let keep = [
            Param::Text,
            Param::FontSize,
            Param::ShapeSize,
            Param::Sides,
            Param::BoxWidth,
            Param::BoxHeight,
        ];
        GraphicLayer {
            uid: self.uid,
            enabled: self.enabled,
            name: self.name.clone(),
            keys: self
                .keys
                .iter()
                .filter(|(p, _)| keep.contains(p))
                .map(|(p, k)| (*p, k.clone()))
                .collect(),
            pin: self.pin,
            ..fresh
        }
    }
}

impl Graphic {
    /// `width × height` 캔버스의 그래픽.
    pub fn new(width: u32, height: u32, layers: Vec<GraphicLayer>) -> Graphic {
        Graphic {
            width,
            height,
            layers,
            roll: Roll::default(),
            time: ResponsiveTime::default(),
            placement: None,
        }
    }

    /// 클립의 이름: 글자 레이어 하나뿐이면 그 첫 줄, 아니면 "그래픽"(도형만 있으면 "모양").
    pub fn clip_name(&self) -> String {
        if let [layer] = self.layers.as_slice() {
            return match &layer.content {
                Content::Text(t) => {
                    let first = t.text.lines().next().unwrap_or("").trim();
                    if first.is_empty() {
                        "그래픽".into()
                    } else {
                        first.into()
                    }
                }
                Content::Shape(_) => "모양".into(),
            };
        }
        "그래픽".into()
    }

    fn content_hash(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.hash(&mut h);
        h.finish()
    }

    /// 렌더 계획에서 이 그래픽을 가리키는 원본 번호(내용이 같으면 같다).
    pub fn source_id(&self) -> AssetId {
        AssetId((1 << 63) | (self.content_hash() >> 1))
    }

    /// 그린 그림 파일 이름(FFmpeg가 작업 폴더에서 읽는다).
    pub fn file_name(&self) -> String {
        format!("graphic-{:016x}.qoi", self.content_hash())
    }

    /// 시간에 따라 바뀌는지(레이어 키프레임, 롤·크롤). 바뀌면 프레임마다 그린다([`Graphic::at`]).
    pub fn animated(&self) -> bool {
        self.roll.mode != RollMode::Off || self.layers.iter().any(|l| !l.keys.is_empty())
    }

    /// 원본 프레임 `frame`(프레임 레이트 `rate`)의 (키프레임을 읽을 시각, 클립 안 시각, 클립 길이) 틱.
    pub fn times(&self, frame: i64, rate: FrameRate) -> (i64, i64, i64) {
        let mt = rate.frame_to_tick(frame).0;
        let Some(p) = self.placement else {
            return (mt, mt, 0);
        };
        let u = mt - p.source_in;
        let t = if self.time.is_on() {
            self.time.remap(u, p.length)
        } else {
            mt
        };
        (t, u, p.length)
    }

    /// 원본 프레임 `frame`에 보이는 레이어들(키프레임을 그 시각의 값으로 바꾼 것). 위치 고정과 롤은 경계를 재야
    /// 하므로 그리는 쪽이 한다.
    pub fn at(&self, frame: i64, rate: FrameRate) -> Graphic {
        let (t, ..) = self.times(frame, rate);
        Graphic {
            layers: self.layers.iter().map(|l| l.evaluated(t)).collect(),
            ..self.clone()
        }
    }

    /// 프레임마다 그린 그림 파일 이름(`frame`번째).
    pub fn frame_name(&self, frame: i64) -> String {
        format!("graphic-{:016x}-{frame:06}.qoi", self.content_hash())
    }

    /// 프레임 그림 파일들의 이름 틀(FFmpeg의 이미지 순서 입력).
    pub fn frame_pattern(&self) -> String {
        format!("graphic-{:016x}-%06d.qoi", self.content_hash())
    }

    /// 렌더 계획에 넣을 원본: 투명한 캔버스 크기의 사진.
    pub fn as_source(&self, rate: FrameRate) -> MediaAsset {
        MediaAsset {
            id: self.source_id(),
            info: MediaInfo {
                path: PathBuf::from(self.file_name()),
                kind: MediaKind::Graphic,
                frame_rate: rate,
                frame_count: 0,
                video: Some(VideoStreamInfo {
                    index: 0,
                    codec: "qoi".into(),
                    width: self.width,
                    height: self.height,
                    pix_fmt: "rgba".into(),
                    color_space: None,
                    hdr: None,
                    interlaced: false,
                    pixel_aspect: None,
                }),
                audio: None,
                notices: Vec::new(),
            },
        }
    }

    /// 다음 레이어 번호.
    pub fn next_uid(&self) -> u64 {
        self.layers.iter().map(|l| l.uid).max().unwrap_or(0) + 1
    }
}

/// 그래픽 클립의 캔버스 원본(프로젝트가 [`GRAPHIC_ASSET`]으로 돌려주는 것).
pub fn canvas(width: u32, height: u32, rate: FrameRate) -> MediaAsset {
    MediaAsset {
        id: GRAPHIC_ASSET,
        info: MediaInfo {
            path: PathBuf::from("그래픽"),
            kind: MediaKind::Graphic,
            frame_rate: rate,
            frame_count: 0,
            video: Some(VideoStreamInfo {
                index: 0,
                codec: "qoi".into(),
                width,
                height,
                pix_fmt: "rgba".into(),
                color_space: None,
                hdr: None,
                interlaced: false,
                pixel_aspect: None,
            }),
            audio: None,
            notices: Vec::new(),
        },
    }
}

/// 그래픽 레이어를 바꾼 까닭(작업 내역 이름).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GraphicEdit {
    /// 패널·효과 컨트롤에서 속성을 바꿨다.
    Property,
    /// 프로그램 모니터에서 글자를 쳤다.
    Text,
    /// 프로그램 모니터에서 옮겼다.
    Move,
    /// 손잡이로 크기를 바꿨다.
    Resize,
    Align,
    Distribute,
    Arrange,
    Reset,
    /// 반응형 디자인 - 위치(고정).
    Pin,
    /// 글자별 스타일.
    CharStyle,
    /// 시계(애니메이션 전환).
    Keyframe,
    /// 키프레임 추가·제거(◆).
    AddKeyframe,
}

impl GraphicEdit {
    pub fn label(self) -> &'static str {
        match self {
            GraphicEdit::Property => "그래픽 속성 변경",
            GraphicEdit::Text => "텍스트 편집",
            GraphicEdit::Move => "그래픽 레이어 이동",
            GraphicEdit::Resize => "그래픽 레이어 크기 변경",
            GraphicEdit::Align => "레이어 정렬",
            GraphicEdit::Distribute => "레이어 분포",
            GraphicEdit::Arrange => "그래픽 레이어 배치",
            GraphicEdit::Reset => "모든 매개변수 재설정",
            GraphicEdit::Pin => "반응형 디자인 - 위치",
            GraphicEdit::CharStyle => "문자 스타일",
            GraphicEdit::Keyframe => "애니메이션 전환",
            GraphicEdit::AddKeyframe => "키프레임 추가/제거",
        }
    }
}

impl crate::timeline::Sequence {
    /// 그래픽 클립을 새로 만든다(FilmCraft `place_video_clip`): 재생 헤드 `at`부터 5초, 재생 헤드에 클립이 있는
    /// 가장 위 비디오 트랙의 바로 위부터 그 구간이 비고 잠기지 않은 트랙을 찾고, 없으면 트랙을 더한다. 캔버스는
    /// 시퀀스 프레임 크기다.
    pub fn new_graphic(
        &mut self,
        mut layer: GraphicLayer,
        at: crate::time::SeqFrame,
        ids: &mut crate::timeline::Ids,
    ) -> Result<crate::model::ClipId, crate::edit::EditError> {
        use crate::time::{SeqFrame, Tick};
        use crate::timeline::{Clip, TrackKind};
        let rate = self.frame_rate();
        let output = self.output();
        let frames = canvas(output.width, output.height, rate).info.placement_frames(rate);
        let at = SeqFrame(at.0.max(0));
        let end = SeqFrame(at.0 + frames);
        let tracks = self.video_tracks();
        let top = tracks
            .iter()
            .rposition(|t| t.clip_at(at).is_some())
            .map_or(0, |i| i + 1);
        let found = (top..tracks.len()).find(|&i| !tracks[i].locked && tracks[i].is_free(at, end, &[]));
        let track = match found {
            Some(i) => tracks[i].id,
            None => self.add_track(TrackKind::Video, ids),
        };
        layer.uid = 1;
        let id = crate::model::ClipId(ids.fresh());
        let clip = Clip {
            id,
            asset: GRAPHIC_ASSET,
            start: at,
            frames,
            source_in: Tick(0),
            link: None,
            disabled: false,
            effects: Default::default(),
            keyframes: Default::default(),
            pace: Default::default(),
            fx: Vec::new(),
            graphic: Some(std::sync::Arc::new(Graphic::new(
                output.width,
                output.height,
                vec![layer],
            ))),
        };
        self.track_mut(track).expect("found or made").place(clip);
        Ok(id)
    }

    /// 그래픽 클립의 내용(잠긴 트랙은 거부).
    fn graphic_mut(&mut self, clip: crate::model::ClipId) -> Result<&mut Graphic, crate::edit::EditError> {
        let target = self.fx_target(clip)?;
        target
            .graphic
            .as_mut()
            .map(std::sync::Arc::make_mut)
            .ok_or(crate::edit::EditError::NoGraphic)
    }

    /// 레이어를 맨 앞에 더한다. 더한 레이어의 자리를 돌려준다.
    pub fn add_graphic_layer(
        &mut self,
        clip: crate::model::ClipId,
        mut layer: GraphicLayer,
    ) -> Result<usize, crate::edit::EditError> {
        let g = self.graphic_mut(clip)?;
        layer.uid = g.next_uid();
        g.layers.push(layer);
        Ok(g.layers.len() - 1)
    }

    /// 레이어들을 바꾼다(자리, 새 레이어). 번호(`uid`)는 그대로 둔다.
    pub fn set_graphic_layers(
        &mut self,
        clip: crate::model::ClipId,
        layers: &[(usize, GraphicLayer)],
    ) -> Result<(), crate::edit::EditError> {
        let g = self.graphic_mut(clip)?;
        let mut changed = false;
        for (index, layer) in layers {
            let slot = g.layers.get_mut(*index).ok_or(crate::edit::EditError::NoGraphic)?;
            let layer = GraphicLayer {
                uid: slot.uid,
                ..layer.clone()
            };
            if *slot != layer {
                *slot = layer;
                changed = true;
            }
        }
        if changed {
            Ok(())
        } else {
            Err(crate::edit::EditError::Unchanged)
        }
    }

    /// 레이어를 지운다(마지막 레이어를 지우면 빈 그래픽이 남는다).
    pub fn remove_graphic_layer(
        &mut self,
        clip: crate::model::ClipId,
        index: usize,
    ) -> Result<(), crate::edit::EditError> {
        let g = self.graphic_mut(clip)?;
        if index >= g.layers.len() {
            return Err(crate::edit::EditError::NoGraphic);
        }
        g.layers.remove(index);
        Ok(())
    }

    /// 레이어를 `from`에서 `to`로 옮긴다(0이 맨 뒤).
    pub fn move_graphic_layer(
        &mut self,
        clip: crate::model::ClipId,
        from: usize,
        to: usize,
    ) -> Result<(), crate::edit::EditError> {
        let g = self.graphic_mut(clip)?;
        if from >= g.layers.len() {
            return Err(crate::edit::EditError::NoGraphic);
        }
        let to = to.min(g.layers.len() - 1);
        if from == to {
            return Err(crate::edit::EditError::Unchanged);
        }
        let layer = g.layers.remove(from);
        g.layers.insert(to, layer);
        Ok(())
    }

    /// 롤·크롤 설정을 바꾼다(시간은 0 아래로 내려가지 않는다).
    pub fn set_roll(&mut self, clip: crate::model::ClipId, roll: Roll) -> Result<(), crate::edit::EditError> {
        let roll = Roll {
            preroll: roll.preroll.max(0),
            ease_in: roll.ease_in.max(0),
            ease_out: roll.ease_out.max(0),
            postroll: roll.postroll.max(0),
            ..roll
        };
        let g = self.graphic_mut(clip)?;
        if g.roll == roll {
            return Err(crate::edit::EditError::Unchanged);
        }
        g.roll = roll;
        Ok(())
    }

    /// 반응형 디자인 - 시간: 인트로·아웃트로 길이(틱). 처음 켤 때 클립의 원본 시작과 길이를 기억하고, 둘 다 0이면
    /// 끈다. 둘을 더해 그래픽보다 길면 거부한다.
    pub fn set_responsive_time(
        &mut self,
        clip: crate::model::ClipId,
        intro: Option<i64>,
        outro: Option<i64>,
    ) -> Result<(), crate::edit::EditError> {
        let rate = self.frame_rate();
        let (source_in, length) = {
            let (_, c) = self.clip(clip).ok_or(crate::edit::EditError::ClipNotFound(clip))?;
            (c.source_in.0, c.source_span(rate).0)
        };
        let g = self.graphic_mut(clip)?;
        let mut t = g.time;
        if !t.is_on() {
            t.design_in = source_in;
            t.design_duration = length;
        }
        if let Some(i) = intro {
            t.intro = i.max(0);
        }
        if let Some(o) = outro {
            t.outro = o.max(0);
        }
        if t.intro + t.outro > t.design_duration {
            return Err(crate::edit::EditError::IntroOutroTooLong);
        }
        if t.intro == 0 && t.outro == 0 {
            t = ResponsiveTime::default();
        }
        if g.time == t {
            return Err(crate::edit::EditError::Unchanged);
        }
        g.time = t;
        Ok(())
    }

    /// 지속 시간 재설정: 5초(다음 클립 앞까지).
    pub fn reset_graphic_duration(&mut self, clip: crate::model::ClipId) -> Result<(), crate::edit::EditError> {
        let rate = self.frame_rate();
        let frames = canvas(1, 1, rate).info.placement_frames(rate);
        let (track, start, now) = {
            let (t, c) = self.clip(clip).ok_or(crate::edit::EditError::ClipNotFound(clip))?;
            if c.graphic.is_none() {
                return Err(crate::edit::EditError::NoGraphic);
            }
            (t.id, c.start, c.frames)
        };
        let next = self
            .track(track)
            .and_then(|t| t.clips().iter().map(|c| c.start.0).filter(|&s| s > start.0).min())
            .unwrap_or(i64::MAX);
        let frames = frames.min(next - start.0).max(1);
        if frames == now {
            return Err(crate::edit::EditError::Unchanged);
        }
        self.fx_target(clip)?.frames = frames;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_reset_follow_filmcraft() {
        let mut layer = GraphicLayer::text(TextLayer {
            text: "  First line\nsecond".into(),
            size: 600,
            ..TextLayer::default()
        });
        assert_eq!(layer.display_name(0), "First line");
        assert_eq!(GraphicLayer::shape(ShapeLayer::default()).display_name(2), "모양 03");
        layer.look.stroke.on = true;
        layer.transform.position = Some((10, 10));
        layer.uid = 7;
        let reset = layer.reset();
        assert!(!reset.look.stroke.on && reset.transform.position.is_none());
        assert_eq!(reset.as_text().unwrap().size, 600, "font size stays");
        assert_eq!(reset.uid, 7);
        let g = Graphic::new(1920, 1080, vec![layer]);
        assert_eq!(g.clip_name(), "First line");
        assert_ne!(g.source_id(), GRAPHIC_ASSET);
        let json = serde_json::to_string(&g).unwrap();
        assert_eq!(serde_json::from_str::<Graphic>(&json).unwrap(), g);
    }
}
