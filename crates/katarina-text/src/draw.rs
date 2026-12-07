//! 그래픽 레이어(글자·도형) 그리기. FilmCraft(`crates/render/src/graphic_clip.rs`)와 같은 순서와 식이다.
//!
//! 레이어 하나는 자기 그림에 아래에서 위로 그린 뒤 레이어 불투명도를 곱해 캔버스에 얹는다:
//!
//! ```text
//!  위    선 1(가운데·안쪽)
//!        선 2(가운데·안쪽)
//!        칠(단색 또는 선형 그레이디언트)
//!        선 1(바깥쪽)
//!        선 2(바깥쪽)
//!        배경 상자
//!  아래  그림자
//! ```
//!
//! 색은 sRGB로 인코딩한 스트레이트 RGBA(0–1)로 받고, 그리기는 미리 곱한 선형 빛에서 한다. 글자는 캔버스
//! 해상도에서 바로 윤곽선을 채운다(늘려 그리지 않는다).

use skrifa::instance::{LocationRef, Size};
use skrifa::{GlyphId, MetadataProvider};

use crate::fonts;
use crate::layout::{self, Layout, ParagraphStyle, TextStyle};
use crate::mask::{self, StrokeKind};
use crate::raster::{self, Affine, Mask, Path, PathBuilder};

/// 가짜 기울임의 기울기(tan 12°).
pub const FAUX_ITALIC_SLANT: f32 = 0.2126;
/// 가짜 굵게: 글자 크기의 2.5 %씩 바깥으로.
pub const FAUX_BOLD: f32 = 0.025;

/// 레이어의 내용.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Text {
        text: String,
        style: TextStyle,
        para: ParagraphStyle,
        /// 글자별 스타일(원문 바이트 범위, 겹치면 나중 것).
        runs: Vec<TextRun>,
    },
    /// 가운데가 원점인 둥근 사각형.
    Rectangle {
        size: (f32, f32),
        radius: f32,
    },
    Ellipse {
        size: (f32, f32),
    },
    Polygon {
        size: (f32, f32),
        sides: usize,
    },
    /// 닫힌 꺾은선(점이 셋보다 적으면 사각형).
    Path {
        points: Vec<(f32, f32)>,
        size: (f32, f32),
    },
}

/// 글자별 스타일 하나: 바이트 범위, 글자 서식, 자기 칠 색(없으면 레이어의 칠), 선 1·2(레이어 것을 덮어 정한
/// 것, 꺼져 있으면 `None`).
#[derive(Clone, Debug, PartialEq)]
pub struct TextRun {
    pub range: std::ops::Range<usize>,
    pub style: TextStyle,
    pub fill: Option<[f32; 4]>,
    pub strokes: [Option<Stroke>; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gradient {
    pub start: [f32; 4],
    pub end: [f32; 4],
    /// 도(0은 왼쪽→오른쪽, +는 화면에서 시계 방향).
    pub angle: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub color: [f32; 4],
    /// 레이어 px.
    pub width: f32,
    pub kind: StrokeKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Background {
    /// 알파에 배경 불투명도가 곱해진 색.
    pub color: [f32; 4],
    pub pad: f32,
    pub radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub color: [f32; 4],
    /// 레이어 px(y가 아래).
    pub offset: (f32, f32),
    pub size: f32,
    pub blur: f32,
}

/// 칠·선·배경·그림자.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub fill: Option<[f32; 4]>,
    pub gradient: Option<Gradient>,
    /// 선 1과 선 2(꺼져 있으면 `None`).
    pub strokes: [Option<Stroke>; 2],
    pub background: Option<Background>,
    pub shadow: Option<Shadow>,
}

/// 그릴 레이어.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerSpec {
    pub content: Content,
    pub look: Look,
    /// 레이어 → 캔버스.
    pub transform: Affine,
    /// 0–1.
    pub opacity: f32,
}

/// 미리 곱한 선형 빛 RGBA 캔버스.
#[derive(Clone, Debug, PartialEq)]
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub data: Vec<[f32; 4]>,
}

fn srgb_to_linear(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(v: f32) -> f32 {
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// sRGB 스트레이트 색 → 미리 곱한 선형.
fn premul(c: [f32; 4]) -> [f32; 4] {
    let a = c[3].clamp(0.0, 1.0);
    [
        srgb_to_linear(c[0]) * a,
        srgb_to_linear(c[1]) * a,
        srgb_to_linear(c[2]) * a,
        a,
    ]
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Canvas {
        Canvas {
            w,
            h,
            data: vec![[0.0; 4]; w * h],
        }
    }

    /// sRGB 스트레이트 알파 RGBA 8비트.
    pub fn rgba8(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.data.len() * 4);
        for p in &self.data {
            let a = p[3].clamp(0.0, 1.0);
            if a <= 0.0 {
                out.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            for v in &p[..3] {
                out.push((linear_to_srgb((v / a).clamp(0.0, 1.0)) * 255.0).round() as u8);
            }
            out.push((a * 255.0).round() as u8);
        }
        out
    }
}

/// 레이어 자기 그림(마스크와 같은 틀).
struct Image {
    x0: i32,
    y0: i32,
    w: usize,
    data: Vec<[f32; 4]>,
}

impl Image {
    /// 색 `c`(미리 곱한 것)를 덮임 `m`으로 칠한다.
    fn paint(&mut self, c: [f32; 4], m: &Mask) {
        if c[3] <= 0.0 {
            return;
        }
        for (p, &a) in self.data.iter_mut().zip(&m.data) {
            if a <= 0.0 {
                continue;
            }
            let keep = 1.0 - c[3] * a;
            for k in 0..4 {
                p[k] = c[k] * a + p[k] * keep;
            }
        }
    }
}

/// 내용의 레이어 공간 논리적 경계 `[x0, y0, x1, y1]`.
pub fn bounds(content: &Content) -> [f32; 4] {
    match content {
        Content::Text { .. } => text_layout(content).map_or([0.0; 4], |l| l.bounds),
        Content::Path { points, size } if points.len() >= 3 => {
            let (mut x0, mut y0, mut x1, mut y1) = (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
            for &(x, y) in points {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
            let _ = size;
            [x0, y0, x1, y1]
        }
        Content::Rectangle { size, .. }
        | Content::Ellipse { size }
        | Content::Polygon { size, .. }
        | Content::Path { size, .. } => [-size.0 / 2.0, -size.1 / 2.0, size.0 / 2.0, size.1 / 2.0],
    }
}

/// 텍스트 레이어의 배치(텍스트가 아니면 `None`).
pub fn text_layout(content: &Content) -> Option<std::sync::Arc<Layout>> {
    match content {
        Content::Text {
            text,
            style,
            para,
            runs,
        } => {
            let runs: Vec<(std::ops::Range<usize>, TextStyle)> =
                runs.iter().map(|r| (r.range.clone(), r.style.clone())).collect();
            Some(layout::layout_rich(text, style, &runs, para))
        }
        _ => None,
    }
}

/// 레이어 공간의 사각형 네 꼭짓점을 변환한 것의 축 정렬 경계.
fn device_box(m: &Affine, r: [f32; 4]) -> [f32; 4] {
    let corners = [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])].map(|p| m.apply(p));
    let mut b = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
    for (x, y) in corners {
        b[0] = b[0].min(x);
        b[1] = b[1].min(y);
        b[2] = b[2].max(x);
        b[3] = b[3].max(y);
    }
    b
}

fn pad(r: [f32; 4], p: f32) -> [f32; 4] {
    [r[0] - p, r[1] - p, r[2] + p, r[3] + p]
}

fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// 내용의 덮임(글자와 밑줄, 또는 도형). `which`는 그릴 스타일 번호(글자만).
fn coverage(content: &Content, m: &Affine, frame: &Mask, which: &dyn Fn(usize) -> bool) -> (Mask, bool) {
    let mut cov = frame.same_frame();
    match content {
        Content::Text { .. } => {
            let Some(lay) = text_layout(content) else {
                return (cov, false);
            };
            if lay.glyphs.is_empty() && lay.decorations.is_empty() {
                return (cov, false);
            }
            let s = m.scale_factor();
            for g in &lay.glyphs {
                if g.size * s < 0.5 || !which(g.run) {
                    continue;
                }
                let face = fonts::face(g.face);
                let Some(font) = face.loaded().and_then(fonts::Loaded::font) else {
                    continue;
                };
                let upem = fonts::metrics(g.face, g.size).units_per_em;
                let k = g.size / upem;
                let slant = if g.synth_italic { FAUX_ITALIC_SLANT } else { 0.0 };
                let glyph_m =
                    m.then_after(&Affine::translate(g.x, g.y))
                        .then_after(&Affine([k, 0.0, slant * k, -k, 0.0, 0.0]));
                let Some(outline) = font.outline_glyphs().get(GlyphId::new(g.id)) else {
                    continue;
                };
                let mut pen = PathBuilder::new(glyph_m);
                let settings = skrifa::outline::DrawSettings::unhinted(Size::unscaled(), LocationRef::default());
                if outline.draw(settings, &mut pen).is_err() {
                    continue;
                }
                let mut path = pen.finish();
                if g.synth_bold {
                    raster::embolden(&mut path, g.size * FAUX_BOLD * s);
                }
                cov.fill(&path);
            }
            let mut pen = PathBuilder::new(*m);
            for (d, run) in lay.decorations.iter().zip(&lay.decoration_runs) {
                if which(*run) {
                    raster::round_rect(&mut pen, *d, 0.0);
                }
            }
            cov.fill(&pen.finish());
            (cov, true)
        }
        _ => {
            cov.fill(&shape_path(content, m));
            (cov, true)
        }
    }
}

/// 도형의 경로(장치 좌표).
fn shape_path(content: &Content, m: &Affine) -> Path {
    let mut pen = PathBuilder::new(*m);
    match content {
        Content::Rectangle { size, radius } => {
            raster::round_rect(
                &mut pen,
                [-size.0 / 2.0, -size.1 / 2.0, size.0 / 2.0, size.1 / 2.0],
                *radius,
            );
        }
        Content::Ellipse { size } => raster::ellipse(&mut pen, 0.0, 0.0, size.0 / 2.0, size.1 / 2.0),
        Content::Polygon { size, sides } => raster::polygon(&mut pen, size.0, size.1, (*sides).clamp(3, 64)),
        Content::Path { points, .. } if points.len() >= 3 => {
            pen.move_to(points[0].0, points[0].1);
            for p in &points[1..] {
                pen.line_to(p.0, p.1);
            }
            pen.close();
        }
        Content::Path { size, .. } => {
            raster::round_rect(
                &mut pen,
                [-size.0 / 2.0, -size.1 / 2.0, size.0 / 2.0, size.1 / 2.0],
                0.0,
            );
        }
        Content::Text { .. } => {}
    }
    pen.finish()
}

/// 레이어를 캔버스에 그린다.
pub fn draw(canvas: &mut Canvas, spec: &LayerSpec) {
    let opacity = spec.opacity.clamp(0.0, 1.0);
    if opacity <= 0.0 || canvas.w == 0 || canvas.h == 0 {
        return;
    }
    let m = spec.transform;
    let s = m.scale_factor().max(1e-6);
    let lb = bounds(&spec.content);
    let look = &spec.look;
    let runs: &[TextRun] = match &spec.content {
        Content::Text { runs, .. } => runs,
        _ => &[],
    };
    let reach = |st: &Stroke| match st.kind {
        StrokeKind::Outer => st.width,
        StrokeKind::Center => st.width / 2.0,
        StrokeKind::Inner => 0.0,
    };
    let stroke_out = look
        .strokes
        .iter()
        .flatten()
        .chain(runs.iter().flat_map(|r| r.strokes.iter().flatten()))
        .map(reach)
        .fold(0.0, f32::max);
    let overhang = match &spec.content {
        Content::Text { style, .. } => 0.35 * runs.iter().map(|r| r.style.size).fold(style.size, f32::max),
        _ => 0.0,
    };
    let mut rbox = device_box(&m, pad(lb, overhang + stroke_out + 2.0 / s));
    if let Some(bg) = &look.background {
        rbox = union(rbox, device_box(&m, pad(lb, bg.pad + 1.0 / s)));
    }
    let mut margin = 2.0;
    let mut shadow_shift = (0, 0);
    if let Some(sh) = &look.shadow {
        let (ox, oy) = m.apply_vector(sh.offset);
        shadow_shift = (ox.round() as i32, oy.round() as i32);
        let grow = (sh.size + sh.blur) * s + 2.0;
        let moved = [
            rbox[0] + ox - grow,
            rbox[1] + oy - grow,
            rbox[2] + ox + grow,
            rbox[3] + oy + grow,
        ];
        rbox = union(rbox, moved);
        margin = (sh.blur + sh.size) * s + ox.abs().max(oy.abs()) + 2.0;
    }
    let x0 = (rbox[0].floor()).max(-margin) as i32;
    let y0 = (rbox[1].floor()).max(-margin) as i32;
    let x1 = (rbox[2].ceil()).min(canvas.w as f32 + margin) as i32;
    let y1 = (rbox[3].ceil()).min(canvas.h as f32 + margin) as i32;
    if x1 <= x0 || y1 <= y0 || !rbox.iter().all(|v| v.is_finite()) {
        return;
    }
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    if w * h > 64 << 20 {
        return;
    }
    let frame = Mask::new(x0, y0, w, h);
    let all = |_: usize| true;
    let (cov, drawn) = coverage(&spec.content, &m, &frame, &all);
    if !drawn && look.background.is_none() {
        return;
    }
    // 글리프나 밑줄이 있는 스타일 번호(0이 레이어).
    let owners: Vec<usize> = match text_layout(&spec.content) {
        Some(l) if !runs.is_empty() => {
            let mut v: Vec<usize> = l
                .glyphs
                .iter()
                .map(|g| g.run)
                .chain(l.decoration_runs.iter().copied())
                .collect();
            v.sort_unstable();
            v.dedup();
            v
        }
        _ => vec![0],
    };
    let group_cov = |group: &[usize]| coverage(&spec.content, &m, &frame, &|r| group.contains(&r)).0;
    // 선: 스타일마다 선이 같으면 전체 덮임으로, 다르면 같은 선끼리 묶은 덮임으로.
    let mut strokes: Vec<(Mask, Stroke)> = Vec::new();
    for slot in 0..2 {
        let style_of = |r: usize| {
            if r == 0 {
                look.strokes[slot]
            } else {
                runs[r - 1].strokes[slot]
            }
        };
        let active = |st: &Stroke| st.width > 0.0 && st.width.is_finite();
        let mut groups: Vec<(Stroke, Vec<usize>)> = Vec::new();
        for &r in &owners {
            if let Some(st) = style_of(r).filter(active) {
                match groups.iter_mut().find(|g| g.0 == st) {
                    Some(g) => g.1.push(r),
                    None => groups.push((st, vec![r])),
                }
            }
        }
        let uniform = owners.iter().all(|&r| style_of(r) == look.strokes[slot]);
        for (st, group) in groups {
            let source = if uniform { cov.clone() } else { group_cov(&group) };
            let mut sm = mask::stroke(&source, st.width * s, st.kind);
            if look.fill.is_none() && st.kind == StrokeKind::Outer {
                for (v, c) in sm.data.iter_mut().zip(&cov.data) {
                    *v = v.min(1.0 - c);
                }
            }
            strokes.push((sm, st));
        }
    }
    // 칠: 스타일마다 자기 색(없으면 레이어 색)으로 묶는다.
    let fills: Vec<(Mask, Option<[f32; 4]>)> = match look.fill {
        None => Vec::new(),
        Some(_) => {
            let colour = |r: usize| if r == 0 { None } else { runs[r - 1].fill };
            let mut groups: Vec<(Option<[f32; 4]>, Vec<usize>)> = Vec::new();
            for &r in &owners {
                let c = colour(r);
                match groups.iter_mut().find(|g| g.0 == c) {
                    Some(g) => g.1.push(r),
                    None => groups.push((c, vec![r])),
                }
            }
            if groups.len() <= 1 && groups.first().is_none_or(|g| g.0.is_none()) {
                vec![(cov.clone(), None)]
            } else {
                // 레이어 색(그레이디언트 포함)이 먼저, 자기 색이 위에.
                groups.sort_by_key(|g| g.0.is_some());
                groups.into_iter().map(|(c, group)| (group_cov(&group), c)).collect()
            }
        }
    };
    let background = look.background.map(|bg| {
        let mut bm = frame.same_frame();
        let mut pen = PathBuilder::new(m);
        raster::round_rect(&mut pen, pad(lb, bg.pad.max(0.0)), bg.radius.max(0.0));
        bm.fill(&pen.finish());
        (bm, bg)
    });
    let mut img = Image {
        x0,
        y0,
        w,
        data: vec![[0.0; 4]; w * h],
    };
    // 1. 그림자.
    if let Some(sh) = &look.shadow {
        let mut u = frame.same_frame();
        let mut take = |src: &Mask| {
            for (a, b) in u.data.iter_mut().zip(&src.data) {
                *a = a.max(*b);
            }
        };
        if look.fill.is_some() {
            take(&cov);
        }
        for (sm, _) in &strokes {
            take(sm);
        }
        if let Some((bm, _)) = &background {
            take(bm);
        }
        if sh.size > 0.0 {
            u = mask::stroke(&u, sh.size * s, StrokeKind::Outer);
        }
        let mut u = mask::shift(&u, shadow_shift.0, shadow_shift.1);
        mask::blur(&mut u, sh.blur * s / 3.0);
        img.paint(premul(sh.color), &u);
    }
    // 2. 배경.
    if let Some((bm, bg)) = &background {
        img.paint(premul(bg.color), bm);
    }
    // 3. 바깥쪽 선(선 2 먼저).
    let order = |k: usize| {
        strokes
            .iter()
            .filter(move |(_, st)| (st.kind == StrokeKind::Outer) == (k == 0))
    };
    let slots: Vec<&(Mask, Stroke)> = order(0).collect();
    for (sm, st) in slots.iter().rev() {
        img.paint(premul(st.color), sm);
    }
    // 4. 칠(레이어 색이나 그레이디언트, 그다음 글자별 색).
    if let Some(base) = look.fill {
        for (mask, own) in &fills {
            match (own, &look.gradient, m.inverse()) {
                (None, Some(g), Some(inv)) => paint_gradient(&mut img, mask, g, lb, &inv),
                (None, ..) => img.paint(premul(base), mask),
                (Some(c), ..) => img.paint(premul(*c), mask),
            }
        }
    }
    // 5. 가운데·안쪽 선.
    let inner: Vec<&(Mask, Stroke)> = order(1).collect();
    for (sm, st) in inner.iter().rev() {
        img.paint(premul(st.color), sm);
    }
    // 6. 레이어 불투명도, 캔버스에 얹기.
    for y in 0..h {
        let cy = y0 + y as i32;
        if cy < 0 || cy as usize >= canvas.h {
            continue;
        }
        for x in 0..w {
            let cx = x0 + x as i32;
            if cx < 0 || cx as usize >= canvas.w {
                continue;
            }
            let src = img.data[y * img.w + x].map(|v| v * opacity);
            if src[3] <= 0.0 {
                continue;
            }
            let dst = &mut canvas.data[cy as usize * canvas.w + cx as usize];
            let keep = 1.0 - src[3];
            for k in 0..4 {
                dst[k] = src[k] + dst[k] * keep;
            }
        }
    }
}

/// 선형 그레이디언트 칠: 레이어 경계를 가로지르고, 각도는 레이어와 함께 돈다.
fn paint_gradient(img: &mut Image, cov: &Mask, g: &Gradient, lb: [f32; 4], inv: &Affine) {
    let (s, c) = g.angle.to_radians().sin_cos();
    let dir = (c, s);
    let centre = ((lb[0] + lb[2]) / 2.0, (lb[1] + lb[3]) / 2.0);
    let half = [(lb[0], lb[1]), (lb[2], lb[1]), (lb[2], lb[3]), (lb[0], lb[3])]
        .iter()
        .map(|p| ((p.0 - centre.0) * dir.0 + (p.1 - centre.1) * dir.1).abs())
        .fold(0.0, f32::max)
        .max(1e-3);
    let lin = |c: [f32; 4]| {
        [
            srgb_to_linear(c[0]),
            srgb_to_linear(c[1]),
            srgb_to_linear(c[2]),
            c[3].clamp(0.0, 1.0),
        ]
    };
    let (a, b) = (lin(g.start), lin(g.end));
    for (i, &alpha) in cov.data.iter().enumerate() {
        if alpha <= 0.0 {
            continue;
        }
        let (x, y) = ((i % cov.w) as i32 + img.x0, (i / cov.w) as i32 + img.y0);
        let q = inv.apply((x as f32 + 0.5, y as f32 + 0.5));
        let t = (((q.0 - centre.0) * dir.0 + (q.1 - centre.1) * dir.1) / half + 1.0) / 2.0;
        let t = t.clamp(0.0, 1.0);
        let mix: [f32; 4] = [0, 1, 2, 3].map(|k| a[k] + (b[k] - a[k]) * t);
        let colour = [mix[0] * mix[3], mix[1] * mix[3], mix[2] * mix[3], mix[3]];
        let p = &mut img.data[i];
        let keep = 1.0 - colour[3] * alpha;
        for k in 0..4 {
            p[k] = colour[k] * alpha + p[k] * keep;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn white_text(text: &str) -> LayerSpec {
        LayerSpec {
            content: Content::Text {
                text: text.into(),
                style: TextStyle::default(),
                para: ParagraphStyle::default(),
                runs: Vec::new(),
            },
            look: Look {
                fill: Some([1.0; 4]),
                ..Look::default()
            },
            transform: Affine::translate(20.0, 120.0),
            opacity: 1.0,
        }
    }

    fn alpha(c: &Canvas, x: usize, y: usize) -> f32 {
        c.data[y * c.w + x][3]
    }

    #[test]
    fn text_fill_strokes_background_and_shadow_land_where_expected() {
        let mut c = Canvas::new(400, 200);
        draw(&mut c, &white_text("HI"));
        // "H"의 왼쪽 기둥은 원점에서 조금 오른쪽, 기준선 위.
        let lit = c.data.iter().filter(|p| p[3] > 0.5).count();
        assert!(lit > 1000, "{lit}");
        assert_eq!(alpha(&c, 10, 10), 0.0);
        // 바깥 선은 글자 둘레를 넓힌다.
        let mut stroked = Canvas::new(400, 200);
        let mut spec = white_text("HI");
        spec.look.strokes[0] = Some(Stroke {
            color: [0.0, 0.0, 0.0, 1.0],
            width: 6.0,
            kind: StrokeKind::Outer,
        });
        draw(&mut stroked, &spec);
        let lit2 = stroked.data.iter().filter(|p| p[3] > 0.5).count();
        assert!(lit2 > lit + 500, "{lit} {lit2}");
        // 배경 상자는 글자 경계 둘레를 칠한다.
        let mut boxed = Canvas::new(400, 200);
        let mut spec = white_text("HI");
        spec.look.background = Some(Background {
            color: [0.0, 0.0, 0.0, 0.75],
            pad: 12.0,
            radius: 0.0,
        });
        draw(&mut boxed, &spec);
        assert!((alpha(&boxed, 15, 30) - 0.75).abs() < 0.01, "{}", alpha(&boxed, 15, 30));
        // 그림자(135°)는 오른쪽 아래.
        let mut shadowed = Canvas::new(400, 200);
        let mut spec = white_text("HI");
        spec.look.shadow = Some(Shadow {
            color: [0.0, 0.0, 0.0, 1.0],
            offset: (20.0, 20.0),
            size: 0.0,
            blur: 0.0,
        });
        draw(&mut shadowed, &spec);
        let dark = shadowed.data.iter().filter(|p| p[3] > 0.5 && p[0] < 0.1).count();
        assert!(dark > 500, "{dark}");
    }

    #[test]
    fn character_runs_get_their_own_size_fill_and_stroke() {
        let mut c = Canvas::new(600, 300);
        let mut spec = white_text("AB");
        if let Content::Text { runs, .. } = &mut spec.content {
            runs.push(TextRun {
                range: 1..2,
                style: TextStyle {
                    size: 200.0,
                    ..TextStyle::default()
                },
                fill: Some([1.0, 0.0, 0.0, 1.0]),
                strokes: [
                    Some(Stroke {
                        color: [0.0, 0.0, 1.0, 1.0],
                        width: 4.0,
                        kind: StrokeKind::Outer,
                    }),
                    None,
                ],
            });
        }
        spec.transform = Affine::translate(20.0, 250.0);
        draw(&mut c, &spec);
        let rgba = c.rgba8();
        let count = |f: &dyn Fn(&[u8]) -> bool| rgba.chunks(4).filter(|p| f(p)).count();
        assert!(count(&|p| p[0] > 240 && p[1] > 240 && p[3] > 240) > 300, "white A");
        assert!(count(&|p| p[0] > 240 && p[1] < 20 && p[3] > 240) > 1500, "big red B");
        assert!(
            count(&|p| p[2] > 240 && p[0] < 20 && p[3] > 240) > 300,
            "blue stroke around B only"
        );
        // 큰 글자가 있는 줄은 위로 높아진다.
        let l = text_layout(&spec.content).unwrap();
        assert!(l.lines[0].ascent > 150.0, "{}", l.lines[0].ascent);
    }

    #[test]
    fn shapes_and_opacity_and_output_bytes() {
        let mut c = Canvas::new(100, 100);
        draw(
            &mut c,
            &LayerSpec {
                content: Content::Rectangle {
                    size: (40.0, 20.0),
                    radius: 0.0,
                },
                look: Look {
                    fill: Some([1.0, 0.0, 0.0, 1.0]),
                    ..Look::default()
                },
                transform: Affine::translate(50.0, 50.0),
                opacity: 0.5,
            },
        );
        let rgba = c.rgba8();
        let at = |x: usize, y: usize| &rgba[(y * 100 + x) * 4..(y * 100 + x) * 4 + 4];
        assert_eq!(at(50, 50), &[255, 0, 0, 128]);
        assert_eq!(at(50, 65), &[0, 0, 0, 0]);
        assert_eq!(at(31, 50)[3], 128);
        assert_eq!(at(29, 50)[3], 0);
    }
}
