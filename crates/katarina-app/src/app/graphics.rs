//! 그래픽 클립 편집의 공통 부분(FilmCraft `crates/engine/src/graphics.rs`, `crates/ui-egui/src/panels/graphics/`와
//! 같다): 고른 레이어, 프로그램 모니터에서의 레이어 자리, 새 글자·도형, 정렬·분포·배치·선택·재설정.
//!
//! - 고른 레이어는 고른 그래픽 클립의 것이다([`GraphicsUi::layers`]). 고른 클립이 바뀌면 비운다.
//! - 새 레이어는 재생 헤드 위에 있는 고른 그래픽 클립에 더하고, 없으면 새 그래픽 클립을 만든다(모니터의
//!   도구). 메뉴의 새 레이어는 언제나 새 클립을 만든다.
//! - 좌표: 캔버스 px(그래픽의 크기) → 클립의 모션 → 시퀀스 px → 모니터의 화면.

use std::cell::RefCell;

use eframe::egui::{Pos2, Rect, pos2};
use katarina_core::graphic::{GraphicEdit, ShapeKind, ShapeLayer, TextLayer};
use katarina_core::{Clip, ClipId, EditCommand, GraphicLayer, SeqFrame};
use katarina_i18n::t;
use katarina_text::raster::Affine;

use super::{Action, KatarinaApp};
use crate::menu::{Arrange, Edge, NewLayer, Spread};
use crate::transform_box::MotionTarget;

/// 프로그램 모니터에서 고치는 글자.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct TextEdit {
    pub clip: ClipId,
    /// 레이어 번호(순서가 바뀌어도 따라간다).
    pub uid: u64,
    /// 바이트 위치.
    pub caret: usize,
    pub anchor: usize,
    /// 이번 입력이 작업 내역에 한 단계를 만들었다(뒤 입력은 거기에 합친다).
    pub started: bool,
}

/// 그래픽 편집 상태.
#[derive(Default)]
pub(super) struct GraphicsUi {
    /// 고른 레이어들이 속한 클립.
    pub clip: Option<ClipId>,
    pub layers: Vec<usize>,
    pub edit: Option<TextEdit>,
    /// 모니터에서 끄는 중인 것.
    pub drag: Option<super::graphics_overlay::Drag>,
    /// 펜 도구로 찍은 점(캔버스 px).
    pub pen: Vec<(f32, f32)>,
    /// 입력기로 조합 중인 글자(아직 넣지 않았다).
    pub preedit: String,
    /// 열린 텍스트 속성 대화상자.
    pub text_properties: Option<TextProperties>,
    /// 기본 그래픽에서 고른 탭(없으면 그래픽 클립을 골랐으면 편집, 아니면 찾아보기).
    pub tab: Option<super::templates::Tab>,
}

/// 텍스트 속성 대화상자: 열 때 본 레이어와 그 값(고치는 값).
#[derive(Clone, Debug)]
pub(super) struct TextProperties {
    pub clip: ClipId,
    pub index: usize,
    /// 단락 텍스트(상자가 있다).
    pub paragraph: bool,
    pub vertical: bool,
    pub ligatures: bool,
}

/// 정렬의 기준.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AlignTo {
    /// 레이어마다 비디오 프레임에.
    Frame,
    /// 고른 레이어들을 둘러싼 상자에.
    Selection,
    /// 고른 레이어들을 한 덩어리로 비디오 프레임에(함께 옮긴다).
    Group,
}

impl GraphicsUi {
    pub fn editing(&self) -> bool {
        self.edit.is_some()
    }
}

/// 그래픽 레이어에 할 일(화면을 그린 뒤 처리한다).
#[derive(Clone, Debug)]
pub(super) enum GraphicAction {
    /// 레이어를 `into` 클립에 더하거나(없으면 새 클립) 고른다. `edit`이면 글자를 고치기 시작한다.
    Add {
        layer: Box<GraphicLayer>,
        into: Option<ClipId>,
        edit: bool,
    },
    /// 레이어들을 바꾼다. `dragging`이면 같은 끌기의 앞 변경에 합친다. `at`이 있으면 레이어는 그 원본 시각에서
    /// 본 모습을 고친 것이라, 키프레임이 있는 값은 그 자리의 키프레임으로 바꾼다(`GraphicLayer::rebase`).
    Set {
        clip: ClipId,
        layers: Vec<(usize, GraphicLayer)>,
        edit: GraphicEdit,
        dragging: bool,
        at: Option<i64>,
    },
}

/// 고른 클립 가운데 첫 그래픽 클립과 그 트랙이 잠겼는지.
pub(super) fn selected_graphic(app: &KatarinaApp) -> Option<(Clip, bool)> {
    let sequence = app.project.sequence()?;
    app.project.selection().iter().find_map(|id| {
        let (track, clip) = sequence.clip(*id)?;
        clip.graphic.as_ref()?;
        Some((clip.clone(), track.locked))
    })
}

/// 명령의 대상 그래픽 클립: 고른 그래픽 클립, 없으면 재생 헤드 위의 맨 위 그래픽 클립.
pub(super) fn target_graphic(app: &KatarinaApp) -> Option<Clip> {
    if let Some((clip, _)) = selected_graphic(app) {
        return Some(clip);
    }
    let sequence = app.project.sequence()?;
    let at = app.project.playhead();
    sequence
        .video_tracks()
        .iter()
        .rev()
        .filter(|t| t.enabled)
        .find_map(|t| t.clip_at(at).filter(|c| c.graphic.is_some() && !c.disabled).cloned())
}

/// 고른 레이어(이 클립의 것일 때만).
pub(super) fn selected_layers(app: &KatarinaApp, clip: ClipId) -> Vec<usize> {
    if app.graphics.clip == Some(clip) {
        app.graphics.layers.clone()
    } else {
        Vec::new()
    }
}

/// 캔버스 → 모니터 화면(클립의 모션 포함). `picture`는 시퀀스 화면을 그린 사각형이다.
pub(super) fn canvas_to_screen(target: &MotionTarget, picture: Rect) -> Affine {
    let (w, h) = (target.sequence.0.max(1) as f32, target.sequence.1.max(1) as f32);
    let (iw, ih) = (target.source.0.max(1) as f32, target.source.1.max(1) as f32);
    let e = target.effects;
    // 기준점을 위치에 놓고 (가로, 세로) 비율로 키운다(렌더와 같다).
    let fit = (w / iw).min(h / ih);
    let (sx, sy) = e.scale_xy();
    let (ax, ay) = e.anchor_px(target.source);
    let (cx, cy) = e.center(target.sequence.0, target.sequence.1);
    Affine::translate(picture.min.x, picture.min.y)
        .then_after(&Affine::scale(picture.width() / w, picture.height() / h))
        .then_after(&Affine::translate(cx as f32, cy as f32))
        .then_after(&Affine::rotate(e.rotation as f32 / 10.0))
        .then_after(&Affine::scale(fit * sx as f32, fit * sy as f32))
        .then_after(&Affine::translate(-ax as f32, -ay as f32))
}

/// 모니터에 보이는 레이어 하나.
#[derive(Clone, Debug)]
pub(super) struct LayerView {
    pub clip: ClipId,
    pub index: usize,
    pub layer: GraphicLayer,
    pub canvas: (u32, u32),
    /// 캔버스 → 화면.
    pub clip_to_screen: Affine,
    /// 레이어 → 화면.
    pub to_screen: Affine,
    /// 레이어 공간의 논리적 경계.
    pub bounds: [f32; 4],
    /// 이 모습을 본 클립 원본 시각(틱).
    pub time: i64,
}

impl LayerView {
    /// 경계의 네 꼭짓점(화면, 왼쪽 위부터 시계 방향).
    pub fn quad(&self) -> [Pos2; 4] {
        let b = self.bounds;
        [(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])].map(|p| {
            let (x, y) = self.to_screen.apply(p);
            pos2(x, y)
        })
    }

    /// 화면 점을 레이어 공간으로.
    pub fn local(&self, p: Pos2) -> Option<(f32, f32)> {
        Some(self.to_screen.inverse()?.apply((p.x, p.y)))
    }

    /// 화면 점이 경계(화면에서 4점 여유) 안에 있는지.
    pub fn hit(&self, p: Pos2) -> bool {
        let Some((x, y)) = self.local(p) else {
            return false;
        };
        let pad = 4.0 / self.to_screen.scale_factor().max(1e-6);
        let b = self.bounds;
        x >= b[0] - pad && x <= b[2] + pad && y >= b[1] - pad && y <= b[3] + pad
    }

    pub fn is_text(&self) -> bool {
        self.layer.as_text().is_some()
    }
}

/// 재생 헤드(클립 안으로 맞춘다)의 클립 원본 시각(틱): 레이어 값을 보이고 키프레임을 찍는 자리.
pub(super) fn time_of(app: &KatarinaApp, clip: &Clip) -> i64 {
    let rate = app
        .project
        .sequence()
        .map_or(katarina_core::FrameRate::new(30, 1).expect("a valid rate"), |s| {
            s.frame_rate()
        });
    clip.key_time(app.project.playhead(), rate).0
}

/// 재생 헤드에서 본 그래픽(키프레임을 그 시각의 값으로 바꾼 레이어들).
pub(super) fn shown(app: &KatarinaApp, clip: &Clip) -> Option<katarina_core::Graphic> {
    let g = clip.graphic.as_ref()?;
    let t = time_of(app, clip);
    let mut out = (**g).clone();
    out.layers = g.layers.iter().map(|l| l.evaluated(t)).collect();
    Some(out)
}

/// 텍스트 속성 ▸ 텍스트 레이어 유형: 포인트 텍스트(상자 없이, 상자가 줄바꿈한 곳은 진짜 줄바꿈으로)나 단락
/// 텍스트(글에 맞춘 상자)로 바꾼다. 글은 화면에서 제자리에 있다: 원점이 첫 기준선과 상자 왼쪽 위 사이를 옮겨 가고
/// 기준점이 그만큼 따라간다. 이미 그 유형이면 `Ok(None)`.
pub(super) fn set_text_type(
    app: &KatarinaApp,
    clip: ClipId,
    index: usize,
    paragraph: bool,
) -> Result<Option<GraphicAction>, &'static str> {
    use katarina_core::graphic::{Content, TextAlign};
    use katarina_core::graphic_design::{Param, Value, compress, range_styles};
    let c = app
        .project
        .sequence()
        .and_then(|s| s.clip(clip))
        .map(|(_, c)| c.clone())
        .ok_or(t!("그래픽 클립이 없습니다."))?;
    let g = c.graphic.as_ref().ok_or(t!("그래픽 클립이 없습니다."))?;
    let stored = g.layers.get(index).ok_or(t!("레이어가 없습니다."))?;
    let t = time_of(app, &c);
    let shown = stored.evaluated(t);
    let tp = shown.as_text().ok_or(t!("글자 레이어가 아닙니다."))?.clone();
    if (tp.box_width > 0) == paragraph {
        return Ok(None);
    }
    if tp.vertical {
        return Err(t!("세로 텍스트는 언제나 포인트 텍스트입니다."));
    }
    let layout = |l: &GraphicLayer| {
        katarina_text::draw::text_layout(&katarina_media::graphic::content(l)).ok_or(t!("글자 레이어가 아닙니다."))
    };
    let with_text = |f: &dyn Fn(&mut katarina_core::graphic::TextLayer)| {
        let mut l = shown.clone();
        if let Content::Text(t) = &mut l.content {
            f(t);
        }
        l
    };
    // 포인트 텍스트의 원점(정렬점)이 너비 `w` 상자의 어디에 오는지.
    let origin_x = |w: f32| match tp.align {
        TextAlign::Center => w / 2.0,
        TextAlign::Right => w,
        TextAlign::Left | TextAlign::Justify => 0.0,
    };
    let (after, shift) = if paragraph {
        let widest = layout(&shown)?.lines.iter().map(|l| l.width).fold(0.0, f32::max);
        // 어느 줄도 줄바꿈하지 않게 조금 넉넉히.
        let w = (widest.ceil() + 1.0).clamp(1.0, 100_000.0);
        let boxed = layout(&with_text(&|t| {
            t.box_width = (w * 10.0) as i32;
            t.box_height = 0;
        }))?;
        let h = (boxed.bounds[3].ceil() + 1.0).clamp(1.0, 100_000.0);
        let after = with_text(&|t| {
            t.box_width = (w * 10.0) as i32;
            t.box_height = (h * 10.0) as i32;
        });
        (after, (origin_x(w), boxed.lines.first().map_or(0.0, |l| l.baseline)))
    } else {
        // 상자가 가린 줄까지 모두.
        let all = layout(&with_text(&|t| t.box_height = 0))?;
        let old = &tp.text;
        let chars = |b: usize| old.get(..b).map_or(0, |s| s.chars().count());
        let n = old.chars().count();
        let styles = range_styles(&tp.runs, n, 0, n);
        let style_at = |i: usize| styles.get(i).cloned().unwrap_or_default();
        let (mut text, mut new_styles) = (String::with_capacity(old.len()), Vec::new());
        for (i, l) in all.lines.iter().enumerate() {
            let line = old.get(l.range.clone()).unwrap_or_default();
            // 줄바꿈한 줄은 다음 줄이 바로 이어진다: 끝 빈칸이 줄바꿈이 된다.
            let wrapped = all.lines.get(i + 1).is_some_and(|next| next.range.start == l.range.end);
            let kept = if wrapped { line.trim_end() } else { line };
            text.push_str(kept);
            let first = chars(l.range.start);
            new_styles.extend((first..first + kept.chars().count()).map(style_at));
            if i + 1 < all.lines.len() {
                text.push('\n');
                let at = if wrapped {
                    chars(l.range.end).saturating_sub(1)
                } else {
                    chars(l.range.end)
                };
                new_styles.push(style_at(at));
            }
        }
        let runs = compress(&new_styles);
        let after = with_text(&|t| {
            t.text = text.clone();
            t.runs = runs.clone();
            t.box_width = 0;
            t.box_height = 0;
        });
        (
            after,
            (
                -origin_x(tp.box_width as f32 / 10.0),
                -all.lines.first().map_or(0.0, |l| l.baseline),
            ),
        )
    };
    let mut layer = stored.rebase(&shown, &after, t, (g.width, g.height));
    if let (Content::Text(o), Some(a)) = (&mut layer.content, after.as_text()) {
        o.runs = a.runs.clone();
    }
    // 기준점(고정 값과 모든 키프레임)을 원점이 옮긴 만큼.
    let (dx, dy) = ((shift.0 * 10.0).round() as i32, (shift.1 * 10.0).round() as i32);
    layer.transform.anchor = (layer.transform.anchor.0 + dx, layer.transform.anchor.1 + dy);
    if let Some(keys) = layer.keys.get_mut(&Param::Anchor) {
        for k in keys {
            if let Value::Point(x, y) = k.value {
                k.value = Value::Point(x + dx, y + dy);
            }
        }
    }
    Ok(Some(GraphicAction::Set {
        clip,
        layers: vec![(index, layer)],
        edit: GraphicEdit::TextType,
        dragging: false,
        at: None,
    }))
}

/// 위치 고정을 잴 그래픽: 재생 헤드 자리에서 보이는 그대로(인트로·아웃트로와 다른 고정까지), 롤만 끄고.
fn measured(app: &KatarinaApp, clip: &Clip) -> Option<katarina_core::Graphic> {
    let rate = app.project.sequence()?.frame_rate();
    let mut g = (*clip.placed_graphic(rate)?).clone();
    g.roll.mode = katarina_core::graphic_design::RollMode::Off;
    let frame = rate.tick_to_frame(clip.key_time(app.project.playhead(), rate));
    Some(katarina_media::graphic::resolved(&g, frame, rate))
}

/// 반응형 디자인 - 위치: 레이어 `index`를 `to`에 `edges` 가장자리로 고정한다(`None`이나 가장자리가 없으면 푼다).
/// 간격은 지금 재생 헤드 자리에서 잰다. 대상 레이어가 없어졌으면 간격은 그대로 둔다.
pub(super) fn pin(
    app: &KatarinaApp,
    clip: &Clip,
    index: usize,
    to: Option<katarina_core::graphic_design::PinTo>,
    edges: [bool; 4],
) -> Option<Action> {
    use katarina_core::graphic_design::{Pin, PinTo};
    let g = clip.graphic.as_ref()?;
    let mut layer = g.layers.get(index)?.clone();
    let canvas = (g.width, g.height);
    layer.pin = match to {
        Some(to) if edges.iter().any(|e| *e) => {
            let shown = measured(app, clip)?;
            let own = katarina_media::graphic::canvas_bounds(shown.layers.get(index)?, canvas);
            let target = match to {
                PinTo::Frame => Some([0.0, 0.0, canvas.0 as f32, canvas.1 as f32]),
                PinTo::Layer(uid) => shown
                    .layers
                    .iter()
                    .find(|l| l.uid == uid)
                    .map(|l| katarina_media::graphic::canvas_bounds(l, canvas)),
            };
            let offsets = match target {
                Some(t) => [0, 1, 2, 3].map(|k| ((own[k] - t[k]) * 10.0).round() as i32),
                None => layer.pin.map_or([0; 4], |p| p.offsets),
            };
            Some(Pin { to, edges, offsets })
        }
        _ => None,
    };
    Some(Action::Graphic(GraphicAction::Set {
        clip: clip.id,
        layers: vec![(index, layer)],
        edit: GraphicEdit::Pin,
        dragging: false,
        at: None,
    }))
}

/// 여러 레이어를 함께 옮길 때(정렬, 분포, 여럿 끌기) 고정 간격도 그만큼 옮겨 옮긴 자리에 남게 한다. 대상도 같이
/// 옮겼으면 대상이 옮긴 만큼은 빼서, 함께 옮기면 간격은 그대로다.
pub(super) fn follow_pins(before: &[(usize, GraphicLayer)], after: &mut [(usize, GraphicLayer)], canvas: (u32, u32)) {
    use katarina_core::graphic_design::PinTo;
    let centre = ((canvas.0 * 5) as i32, (canvas.1 * 5) as i32);
    let pos = |l: &GraphicLayer| l.transform.position.unwrap_or(centre);
    let deltas: Vec<(u64, (i32, i32))> = before
        .iter()
        .zip(after.iter())
        .map(|((_, b), (_, a))| (b.uid, (pos(a).0 - pos(b).0, pos(a).1 - pos(b).1)))
        .collect();
    for (k, (_, layer)) in after.iter_mut().enumerate() {
        let Some(pin) = &mut layer.pin else { continue };
        let (mut dx, mut dy) = deltas[k].1;
        if let PinTo::Layer(uid) = pin.to
            && let Some((_, (tx, ty))) = deltas.iter().find(|(u, _)| *u == uid)
        {
            dx -= tx;
            dy -= ty;
        }
        pin.offsets[0] += dx;
        pin.offsets[2] += dx;
        pin.offsets[1] += dy;
        pin.offsets[3] += dy;
    }
}

/// 클립의 캔버스 → 화면.
pub(super) fn clip_matrix(app: &KatarinaApp, clip: &Clip, picture: Rect) -> Option<Affine> {
    let g = clip.graphic.as_ref()?;
    let sequence = app.project.sequence()?;
    let output = sequence.output();
    let target = MotionTarget {
        effects: clip.effects_at(app.project.playhead(), sequence.frame_rate()),
        source: (g.width, g.height),
        sequence: (output.width, output.height),
    };
    Some(canvas_to_screen(&target, picture))
}

/// 레이어 하나의 모니터 자리(원본 시각 `time`에서 본 모습).
pub(super) fn layer_view(clip: &Clip, index: usize, clip_to_screen: Affine, time: i64) -> Option<LayerView> {
    let g = clip.graphic.as_ref()?;
    let layer = g.layers.get(index)?.evaluated(time);
    let canvas = (g.width, g.height);
    let spec = katarina_media::graphic::layer_spec(&layer, canvas);
    Some(LayerView {
        clip: clip.id,
        index,
        canvas,
        clip_to_screen,
        to_screen: clip_to_screen.then_after(&spec.transform),
        bounds: katarina_text::draw::bounds(&spec.content),
        layer,
        time,
    })
}

/// 재생 헤드에 보이는 레이어들, 맨 앞부터(위 트랙부터, 클립 안에서는 앞 레이어부터). 숨긴 레이어는 뺀다.
pub(super) fn visible_layers(app: &KatarinaApp, picture: Rect) -> Vec<LayerView> {
    let Some(sequence) = app.project.sequence() else {
        return Vec::new();
    };
    let at = app.project.playhead();
    let mut out = Vec::new();
    for track in sequence.video_tracks().iter().rev().filter(|t| t.enabled) {
        let Some(clip) = track.clip_at(at).filter(|c| !c.disabled && c.graphic.is_some()) else {
            continue;
        };
        let Some(m) = clip_matrix(app, clip, picture) else {
            continue;
        };
        let count = clip.graphic.as_ref().map_or(0, |g| g.layers.len());
        let time = time_of(app, clip);
        for index in (0..count).rev() {
            if let Some(view) = layer_view(clip, index, m, time).filter(|v| v.layer.enabled) {
                out.push(view);
            }
        }
    }
    out
}

/// 새 레이어를 넣을 클립: 재생 헤드 위에 있는 고른 그래픽 클립.
pub(super) fn layer_target(app: &KatarinaApp) -> Option<Clip> {
    selected_graphic(app)
        .filter(|(c, locked)| !locked && c.contains(app.project.playhead()))
        .map(|(c, _)| c)
}

/// 시퀀스 프레임의 높이(새 글자 크기는 1080줄에 100px).
fn frame_size(app: &KatarinaApp) -> (u32, u32) {
    app.project
        .sequence()
        .map_or((1920, 1080), |s| (s.output().width, s.output().height))
}

thread_local! {
    /// 설정 ▸ 그래픽 ▸ 텍스트에서 새 글자 레이어가 받는 (기본 글꼴, 합자). 글꼴이 비면 [`TextLayer`]의 기본 글꼴.
    static TEXT_DEFAULTS: RefCell<(String, bool)> = const { RefCell::new((String::new(), true)) };
}

/// 설정 ▸ 그래픽 ▸ 텍스트의 "기본 자막 및 텍스트 글꼴"과 "합자"를 이 스레드가 만드는 새 글자 레이어에 쓴다(FilmCraft와
/// 같이 이미 있는 레이어는 그대로다).
pub(super) fn set_text_defaults(prefs: &crate::prefs::GraphicsPrefs) {
    TEXT_DEFAULTS.with(|d| *d.borrow_mut() = (prefs.default_font.trim().to_string(), prefs.ligatures));
}

/// 새 글자 레이어: 흰 글자(설정 ▸ 그래픽의 기본 글꼴, 기본은 Inter), `size_px` 크기.
pub(super) fn new_text(text: &str, size_px: f32, position: (f32, f32)) -> GraphicLayer {
    let (font, ligatures) = TEXT_DEFAULTS.with(|d| d.borrow().clone());
    let base = TextLayer::default();
    let mut layer = GraphicLayer::text(TextLayer {
        text: text.into(),
        size: (size_px * 10.0).round() as i32,
        font: if font.is_empty() { base.font.clone() } else { font },
        ligatures,
        ..base
    });
    layer.transform.position = Some(tenths2(position));
    layer
}

/// 새 세로 텍스트 레이어(언제나 포인트 텍스트).
pub(super) fn new_vertical_text(text: &str, size_px: f32, position: (f32, f32)) -> GraphicLayer {
    let mut layer = new_text(text, size_px, position);
    if let katarina_core::graphic::Content::Text(t) = &mut layer.content {
        t.vertical = true;
    }
    layer
}

/// 새 도형 레이어(빨간 칠).
pub(super) fn new_shape(shape: ShapeKind, size: (f32, f32), position: (f32, f32)) -> GraphicLayer {
    let mut layer = GraphicLayer::shape(ShapeLayer {
        shape,
        size: tenths2(size),
        ..ShapeLayer::default()
    });
    layer.transform.position = Some(tenths2(position));
    layer
}

pub(super) fn tenths2((x, y): (f32, f32)) -> (i32, i32) {
    ((x * 10.0).round() as i32, (y * 10.0).round() as i32)
}

/// 문자 도구로 만드는 글자의 크기: 1080줄에 100px.
pub(super) fn type_tool_size(app: &KatarinaApp) -> f32 {
    (100.0 * frame_size(app).1 as f32 / 1080.0).round()
}

/// 그래픽 메뉴의 새 레이어(언제나 새 클립, 프레임 가운데).
pub(super) fn menu_new(app: &KatarinaApp, what: NewLayer) -> Option<Action> {
    app.project.sequence()?;
    let (w, h) = frame_size(app);
    let centre = (w as f32 / 2.0, h as f32 / 2.0);
    let layer = match what {
        NewLayer::Text => new_text(t!("새 텍스트"), 100.0, centre),
        NewLayer::VerticalText => new_vertical_text(t!("새 텍스트"), 100.0, centre),
        NewLayer::FromFile => return None,
        NewLayer::Rectangle => new_shape(ShapeKind::Rectangle, (400.0, 200.0), centre),
        NewLayer::Ellipse => new_shape(ShapeKind::Ellipse, (400.0, 200.0), centre),
        NewLayer::Polygon => {
            let mut l = new_shape(ShapeKind::Polygon, (300.0, 300.0), centre);
            if let katarina_core::graphic::Content::Shape(s) = &mut l.content {
                s.sides = 60;
            }
            l
        }
    };
    Some(Action::Graphic(GraphicAction::Add {
        layer: Box::new(layer),
        into: None,
        edit: false,
    }))
}

/// 레이어의 캔버스 위 축 정렬 경계.
pub(super) fn canvas_box(layer: &GraphicLayer, canvas: (u32, u32)) -> [f32; 4] {
    katarina_media::graphic::canvas_bounds(layer, canvas)
}

/// 레이어를 캔버스 px `(dx, dy)`만큼 옮긴 것.
pub(super) fn moved(layer: &GraphicLayer, canvas: (u32, u32), (dx, dy): (f32, f32)) -> GraphicLayer {
    let mut l = layer.clone();
    let (x, y) = layer
        .transform
        .position
        .map_or((canvas.0 as f32 / 2.0, canvas.1 as f32 / 2.0), |(x, y)| {
            (x as f32 / 10.0, y as f32 / 10.0)
        });
    l.transform.position = Some(tenths2((x + dx, y + dy)));
    l
}

/// 대상 클립과 레이어들(고른 레이어, 없으면 맨 앞 레이어).
fn target_layers(app: &KatarinaApp) -> Option<(Clip, Vec<usize>)> {
    let clip = target_graphic(app)?;
    let count = clip.graphic.as_ref()?.layers.len();
    if count == 0 {
        return None;
    }
    let mut layers = selected_layers(app, clip.id);
    layers.retain(|&i| i < count);
    if layers.is_empty() {
        layers.push(count - 1);
    }
    Some((clip, layers))
}

/// 비디오 프레임(또는 선택 영역)에 정렬. 그룹이면 고른 레이어들을 둘러싼 상자를 프레임에 맞추는 만큼 모두
/// 함께 옮긴다.
pub(super) fn align(app: &KatarinaApp, edge: Edge, to: AlignTo) -> Option<Action> {
    let (clip, layers) = target_layers(app)?;
    let time = time_of(app, &clip);
    let g = &shown(app, &clip)?;
    let canvas = (g.width, g.height);
    let mut boxes: Vec<[f32; 4]> = layers.iter().map(|&i| canvas_box(&g.layers[i], canvas)).collect();
    let union = boxes
        .iter()
        .copied()
        .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])?;
    let frame = [0.0, 0.0, canvas.0 as f32, canvas.1 as f32];
    let reference = match to {
        AlignTo::Selection if boxes.len() >= 2 => union,
        AlignTo::Group => {
            boxes.iter_mut().for_each(|b| *b = union);
            frame
        }
        _ => frame,
    };
    let mut changes: Vec<(usize, GraphicLayer)> = layers
        .iter()
        .zip(&boxes)
        .map(|(&i, b)| {
            let r = reference;
            let delta = match edge {
                Edge::Left => (r[0] - b[0], 0.0),
                Edge::Right => (r[2] - b[2], 0.0),
                Edge::HCenter => ((r[0] + r[2]) / 2.0 - (b[0] + b[2]) / 2.0, 0.0),
                Edge::Top => (0.0, r[1] - b[1]),
                Edge::Bottom => (0.0, r[3] - b[3]),
                Edge::VCenter => (0.0, (r[1] + r[3]) / 2.0 - (b[1] + b[3]) / 2.0),
            };
            (i, moved(&g.layers[i], canvas, delta))
        })
        .collect();
    let before: Vec<(usize, GraphicLayer)> = changes.iter().map(|(i, _)| (*i, g.layers[*i].clone())).collect();
    follow_pins(&before, &mut changes, canvas);
    Some(Action::Graphic(GraphicAction::Set {
        clip: clip.id,
        layers: changes,
        edit: GraphicEdit::Align,
        dragging: false,
        at: Some(time),
    }))
}

/// 분포(레이어 셋 이상).
pub(super) fn distribute(app: &KatarinaApp, how: Spread, all: bool) -> Option<Action> {
    let (clip, mut layers) = target_layers(app)?;
    let time = time_of(app, &clip);
    let g = &shown(app, &clip)?;
    if all {
        layers = (0..g.layers.len()).collect();
    }
    if layers.len() < 3 {
        return None;
    }
    let canvas = (g.width, g.height);
    let vertical = matches!(how, Spread::Vertical | Spread::VerticalSpace);
    let (lo, hi) = if vertical { (1, 3) } else { (0, 2) };
    let mut items: Vec<(usize, [f32; 4])> = layers.iter().map(|&i| (i, canvas_box(&g.layers[i], canvas))).collect();
    items.sort_by(|a, b| ((a.1[lo] + a.1[hi]) / 2.0).total_cmp(&((b.1[lo] + b.1[hi]) / 2.0)));
    let n = items.len();
    let mut changes = Vec::new();
    match how {
        Spread::Vertical | Spread::Horizontal => {
            let first = (items[0].1[lo] + items[0].1[hi]) / 2.0;
            let last = (items[n - 1].1[lo] + items[n - 1].1[hi]) / 2.0;
            for (k, (i, b)) in items.iter().enumerate() {
                let want = first + (last - first) * k as f32 / (n - 1) as f32;
                let d = want - (b[lo] + b[hi]) / 2.0;
                changes.push((
                    *i,
                    moved(&g.layers[*i], canvas, if vertical { (0.0, d) } else { (d, 0.0) }),
                ));
            }
        }
        Spread::VerticalSpace | Spread::HorizontalSpace => {
            let span = items.iter().map(|i| i.1[hi]).fold(f32::NEG_INFINITY, f32::max) - items[0].1[lo];
            let sizes: f32 = items.iter().map(|i| i.1[hi] - i.1[lo]).sum();
            let gap = (span - sizes) / (n - 1) as f32;
            let mut at = items[0].1[lo];
            for (i, b) in &items {
                let d = at - b[lo];
                changes.push((
                    *i,
                    moved(&g.layers[*i], canvas, if vertical { (0.0, d) } else { (d, 0.0) }),
                ));
                at += b[hi] - b[lo] + gap;
            }
        }
    }
    let before: Vec<(usize, GraphicLayer)> = changes.iter().map(|(i, _)| (*i, g.layers[*i].clone())).collect();
    follow_pins(&before, &mut changes, canvas);
    Some(Action::Graphic(GraphicAction::Set {
        clip: clip.id,
        layers: changes,
        edit: GraphicEdit::Distribute,
        dragging: false,
        at: Some(time),
    }))
}

/// 배치: 대상 레이어의 앞뒤 순서를 바꾼다. 옮긴 레이어만 고른다.
pub(super) fn arrange(app: &mut KatarinaApp, how: Arrange) -> Option<EditCommand> {
    let (clip, layers) = target_layers(app)?;
    let n = clip.graphic.as_ref()?.layers.len();
    let from = layers[0];
    let to = match how {
        Arrange::Front => n - 1,
        Arrange::Forward => (from + 1).min(n - 1),
        Arrange::Backward => from.saturating_sub(1),
        Arrange::Back => 0,
    };
    app.graphics.clip = Some(clip.id);
    app.graphics.layers = vec![to];
    Some(EditCommand::MoveGraphicLayer {
        clip: clip.id,
        from,
        to,
    })
}

/// 모든 매개변수 재설정: 고른 레이어(없으면 모든 레이어).
pub(super) fn reset_all(app: &KatarinaApp) -> Option<Action> {
    let clip = target_graphic(app)?;
    let g = clip.graphic.as_ref()?;
    let mut layers = selected_layers(app, clip.id);
    if layers.is_empty() {
        layers = (0..g.layers.len()).collect();
    }
    let changes = layers
        .into_iter()
        .filter_map(|i| Some((i, g.layers.get(i)?.reset())))
        .collect();
    Some(Action::Graphic(GraphicAction::Set {
        clip: clip.id,
        layers: changes,
        edit: GraphicEdit::Reset,
        dragging: false,
        at: None,
    }))
}

/// 다음·이전 그래픽 클립을 고른다(시작 시간, 아래 트랙부터의 순서). 재생 헤드가 그 클립 밖이면 그 시작으로 간다.
pub(super) fn select_graphic(app: &mut KatarinaApp, next: bool) -> Option<SeqFrame> {
    let sequence = app.project.sequence()?;
    let mut all: Vec<(i64, usize, ClipId, SeqFrame, SeqFrame)> = Vec::new();
    for (ti, t) in sequence.video_tracks().iter().enumerate() {
        for c in t.clips().iter().filter(|c| c.graphic.is_some()) {
            all.push((c.start.0, ti, c.id, c.start, c.end()));
        }
    }
    all.sort();
    let current = selected_graphic(app).map(|(c, _)| c.id);
    let at = app.project.playhead();
    let pick = match current.and_then(|id| all.iter().position(|e| e.2 == id)) {
        Some(i) if next => all.get(i + 1),
        Some(i) => i.checked_sub(1).and_then(|i| all.get(i)),
        None if next => all.iter().find(|e| e.3 >= at).or(all.first()),
        None => all.iter().rev().find(|e| e.3 < at).or(all.last()),
    }?;
    let (id, start, end) = (pick.2, pick.3, pick.4);
    app.project.select(Some(id));
    app.graphics.clip = Some(id);
    app.graphics.layers.clear();
    (!(start <= at && at < end)).then_some(start)
}

/// 다음·이전 레이어를 고른다(끝에서 돌아간다).
pub(super) fn select_layer(app: &mut KatarinaApp, next: bool) {
    let Some(clip) = target_graphic(app) else { return };
    let n = clip.graphic.as_ref().map_or(0, |g| g.layers.len());
    if n == 0 {
        return;
    }
    let current = selected_layers(app, clip.id).first().copied();
    let pick = match current {
        Some(l) if next => (l + 1) % n,
        Some(l) => (l + n - 1) % n,
        None if next => 0,
        None => n - 1,
    };
    app.project.select(Some(clip.id));
    app.graphics.clip = Some(clip.id);
    app.graphics.layers = vec![pick];
}

/// 고른 클립이 바뀌었으면 레이어 선택과 글자 편집을 놓는다.
pub(super) fn settle(app: &mut KatarinaApp) {
    let selected = selected_graphic(app).map(|(c, _)| c);
    let Some(clip) = selected else {
        app.graphics.layers.clear();
        app.graphics.clip = None;
        app.graphics.edit = None;
        return;
    };
    if app.graphics.clip != Some(clip.id) {
        app.graphics.clip = Some(clip.id);
        app.graphics.layers.clear();
    }
    let n = clip.graphic.as_ref().map_or(0, |g| g.layers.len());
    app.graphics.layers.retain(|&i| i < n);
    if let Some(edit) = &app.graphics.edit {
        let alive = edit.clip == clip.id
            && clip
                .graphic
                .as_ref()
                .is_some_and(|g| g.layers.iter().any(|l| l.uid == edit.uid && l.as_text().is_some()));
        if !alive {
            app.graphics.edit = None;
        }
    }
}
