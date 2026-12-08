//! 그래픽 클립 그리기: 코어의 레이어([`katarina_core::graphic`])를 글자 엔진의 레이어([`katarina_text::draw`])로
//! 바꿔 캔버스에 그린다. FilmCraft(`crates/project/src/graphic.rs`의 `eval_layer`)와 같은 값 계산이다.
//!
//! 그린 그림은 QOI 파일로 작업 폴더에 둔다. 렌더 계획은 그 파일을 사진처럼 읽는다
//! ([`katarina_core::Graphic::file_name`]).

use katarina_core::FrameRate;
use katarina_core::graphic::{self as g, Content, FillKind, Graphic, GraphicLayer, ShapeKind, StrokeKind};
use katarina_core::graphic_design::{self as design, CharStyle, PinNode};
use katarina_text::draw::{self, Background, Canvas, Gradient, LayerSpec, Look, Shadow, Stroke, TextRun};
use katarina_text::layout::{Align, Caps, ParagraphStyle, TextStyle};
use katarina_text::mask;
use katarina_text::raster::Affine;

fn tenths(v: i32) -> f32 {
    v as f32 / 10.0
}

fn colour(c: g::Rgba) -> [f32; 4] {
    c.map(|v| f32::from(v) / 255.0)
}

/// 레이어 공간 → 캔버스: `이동(위치) · 회전 · 비율 · 이동(−기준점)`. 위치가 없으면 캔버스 가운데.
pub fn transform(layer: &GraphicLayer, canvas: (u32, u32)) -> Affine {
    let t = &layer.transform;
    let (px, py) = t
        .position
        .map_or((canvas.0 as f32 / 2.0, canvas.1 as f32 / 2.0), |(x, y)| {
            (tenths(x), tenths(y))
        });
    let s = tenths(t.scale) / 100.0;
    let sw = if t.uniform_scale {
        s
    } else {
        tenths(t.scale_width) / 100.0
    };
    Affine::translate(px, py)
        .then_after(&Affine::rotate(tenths(t.rotation)))
        .then_after(&Affine::scale(sw, s))
        .then_after(&Affine::translate(-tenths(t.anchor.0), -tenths(t.anchor.1)))
}

fn caps(c: g::Caps) -> Caps {
    match c {
        g::Caps::Normal => Caps::Normal,
        g::Caps::All => Caps::All,
        g::Caps::Small => Caps::Small,
    }
}

/// 선 하나(꺼져 있거나 너비가 0이면 `None`).
fn stroke_of(on: bool, color: g::Rgba, width: i32, kind: StrokeKind) -> Option<Stroke> {
    let width = tenths(width).clamp(0.0, 1000.0);
    (on && width > 0.0).then(|| Stroke {
        color: colour(color),
        width,
        kind: match kind {
            StrokeKind::Outer => mask::StrokeKind::Outer,
            StrokeKind::Center => mask::StrokeKind::Center,
            StrokeKind::Inner => mask::StrokeKind::Inner,
        },
    })
}

/// 글자별 스타일을 글자 엔진의 것으로: 글자 범위를 바이트 범위로, 덮어쓴 값은 레이어 값에 얹는다.
fn text_runs(layer: &GraphicLayer, t: &g::TextLayer, base: &TextStyle) -> Vec<TextRun> {
    let bytes: Vec<usize> = t.text.char_indices().map(|(i, _)| i).chain([t.text.len()]).collect();
    let n = bytes.len() - 1;
    let l = &layer.look;
    t.runs
        .iter()
        .filter(|r| !r.style.is_empty() && r.start.min(n) < r.end.min(n))
        .map(|r| {
            let c: &CharStyle = &r.style;
            TextRun {
                range: bytes[r.start.min(n)]..bytes[r.end.min(n)],
                style: TextStyle {
                    family: c
                        .font
                        .clone()
                        .filter(|f| !f.is_empty())
                        .unwrap_or_else(|| base.family.clone()),
                    style: c
                        .font_style
                        .clone()
                        .filter(|f| !f.is_empty())
                        .unwrap_or_else(|| base.style.clone()),
                    size: c.size.map_or(base.size, |v| tenths(v).max(0.1)),
                    tracking: c.tracking.map_or(base.tracking, tenths),
                    baseline_shift: c.baseline_shift.map_or(base.baseline_shift, tenths),
                    faux_bold: c.faux_bold.unwrap_or(base.faux_bold),
                    faux_italic: c.faux_italic.unwrap_or(base.faux_italic),
                    caps: c.caps.map_or(base.caps, caps),
                    underline: c.underline.unwrap_or(base.underline),
                    strikethrough: c.strikethrough.unwrap_or(base.strikethrough),
                    ..base.clone()
                },
                fill: c.fill.map(colour),
                strokes: [
                    stroke_of(
                        c.stroke.unwrap_or(l.stroke.on),
                        c.stroke_color.unwrap_or(l.stroke.color),
                        c.stroke_width.unwrap_or(l.stroke.width),
                        c.stroke_kind.unwrap_or(l.stroke.kind),
                    ),
                    stroke_of(
                        c.stroke2.unwrap_or(l.stroke2.on),
                        c.stroke2_color.unwrap_or(l.stroke2.color),
                        c.stroke2_width.unwrap_or(l.stroke2.width),
                        c.stroke2_kind.unwrap_or(l.stroke2.kind),
                    ),
                ],
            }
        })
        .collect()
}

/// 레이어의 내용(레이어 공간).
pub fn content(layer: &GraphicLayer) -> draw::Content {
    match &layer.content {
        Content::Text(t) => {
            let boxed = t.box_width > 0 && !t.vertical;
            let style = TextStyle {
                family: t.font.clone(),
                style: t.font_style.clone(),
                size: tenths(t.size).max(0.1),
                tracking: tenths(t.tracking),
                kerning: t.kerning,
                ligatures: t.ligatures,
                baseline_shift: tenths(t.baseline_shift),
                faux_bold: t.faux_bold,
                faux_italic: t.faux_italic,
                caps: caps(t.caps),
                underline: t.underline,
                strikethrough: t.strikethrough,
            };
            draw::Content::Text {
                text: t.text.clone(),
                runs: text_runs(layer, t, &style),
                style,
                para: ParagraphStyle {
                    align: match t.align {
                        g::TextAlign::Left => Align::Left,
                        g::TextAlign::Center => Align::Center,
                        g::TextAlign::Right => Align::Right,
                        g::TextAlign::Justify => Align::Justify,
                    },
                    leading: tenths(t.leading),
                    width: boxed.then(|| tenths(t.box_width).max(0.0)),
                    height: (boxed && t.box_height > 0).then(|| tenths(t.box_height)),
                    rtl: None,
                    vertical: t.vertical,
                },
            }
        }
        Content::Shape(s) => {
            let size = (tenths(s.size.0).max(0.0), tenths(s.size.1).max(0.0));
            match s.shape {
                ShapeKind::Rectangle => draw::Content::Rectangle {
                    size,
                    radius: tenths(s.corner_radius).max(0.0),
                },
                ShapeKind::Ellipse => draw::Content::Ellipse { size },
                ShapeKind::Polygon => draw::Content::Polygon {
                    size,
                    sides: (tenths(s.sides).round() as usize).clamp(3, 64),
                },
                ShapeKind::Path => draw::Content::Path {
                    points: s.points.iter().map(|&(x, y)| (tenths(x), tenths(y))).collect(),
                    size,
                },
            }
        }
    }
}

/// 레이어의 모양(칠, 선, 배경, 그림자).
pub fn look(layer: &GraphicLayer) -> Look {
    let l = &layer.look;
    let stroke = |s: &g::StrokeStyle| stroke_of(s.on, s.color, s.width, s.kind);
    let with_opacity = |c: g::Rgba, opacity: i32| {
        let mut c = colour(c);
        c[3] *= (tenths(opacity) / 100.0).clamp(0.0, 1.0);
        c
    };
    let finite = |v: i32| tenths(v).clamp(0.0, 1000.0);
    Look {
        fill: l.fill.then(|| colour(l.fill_color)),
        gradient: (l.fill && l.fill_kind == FillKind::LinearGradient).then(|| Gradient {
            start: colour(l.gradient_start),
            end: colour(l.gradient_end),
            angle: tenths(l.gradient_angle),
        }),
        strokes: [stroke(&l.stroke), stroke(&l.stroke2)],
        background: l.background.then(|| Background {
            color: with_opacity(l.background_color, l.background_opacity),
            pad: tenths(l.background_size).max(0.0),
            radius: tenths(l.background_radius).max(0.0),
        }),
        shadow: l.shadow.then(|| {
            let a = (tenths(l.shadow_angle) - 90.0).to_radians();
            let d = finite(l.shadow_distance);
            Shadow {
                color: with_opacity(l.shadow_color, l.shadow_opacity),
                offset: (a.cos() * d, a.sin() * d),
                size: finite(l.shadow_size),
                blur: finite(l.shadow_blur),
            }
        }),
    }
}

/// 그릴 레이어(캔버스 `canvas` 크기).
pub fn layer_spec(layer: &GraphicLayer, canvas: (u32, u32)) -> LayerSpec {
    LayerSpec {
        content: content(layer),
        look: look(layer),
        transform: transform(layer, canvas),
        opacity: (tenths(layer.transform.opacity) / 100.0).clamp(0.0, 1.0),
    }
}

/// 레이어의 캔버스 위 축 정렬 경계(선·그림자·배경 빼고).
pub fn canvas_bounds(layer: &GraphicLayer, canvas: (u32, u32)) -> [f32; 4] {
    let spec = layer_spec(layer, canvas);
    let b = draw::bounds(&spec.content);
    let corners = [(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])].map(|p| spec.transform.apply(p));
    let mut r = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
    for (x, y) in corners {
        r[0] = r[0].min(x);
        r[1] = r[1].min(y);
        r[2] = r[2].max(x);
        r[3] = r[3].max(y);
    }
    r
}

fn shift_position(layer: &mut GraphicLayer, canvas: (u32, u32), dx: f32, dy: f32) {
    let (x, y) = layer
        .transform
        .position
        .map_or((canvas.0 as f32 / 2.0, canvas.1 as f32 / 2.0), |(x, y)| {
            (tenths(x), tenths(y))
        });
    layer.transform.position = Some((((x + dx) * 10.0).round() as i32, ((y + dy) * 10.0).round() as i32));
}

/// 원본 프레임 `frame`(프레임 레이트 `rate`)에 보이는 그래픽: 키프레임을 그 시각의 값으로, 위치 고정을 풀고(도형은
/// 크기가 바뀌고 모두 자리가 옮겨진다), 롤·크롤만큼 옮긴 것(FilmCraft와 같은 순서).
pub fn resolved(graphic: &Graphic, frame: i64, rate: FrameRate) -> Graphic {
    let mut g = graphic.at(frame, rate);
    let canvas = (g.width.max(1), g.height.max(1));
    // 위치 고정.
    if g.layers.iter().any(|l| l.pin.is_some()) {
        let nodes: Vec<PinNode> = g
            .layers
            .iter()
            .map(|l| PinNode {
                uid: l.uid,
                pin: l.pin,
                bounds: canvas_bounds(l, canvas),
                resizable: l.as_shape().is_some(),
            })
            .collect();
        let frame_box = [0.0, 0.0, canvas.0 as f32, canvas.1 as f32];
        let out = design::resolve_pins(&nodes, frame_box);
        for ((layer, node), new) in g.layers.iter_mut().zip(&nodes).zip(out) {
            if new == node.bounds {
                continue;
            }
            if let Content::Shape(s) = &mut layer.content {
                let (ow, oh) = (node.bounds[2] - node.bounds[0], node.bounds[3] - node.bounds[1]);
                let kx = if ow <= 1e-9 { 1.0 } else { (new[2] - new[0]) / ow };
                let ky = if oh <= 1e-9 { 1.0 } else { (new[3] - new[1]) / oh };
                if (kx - 1.0).abs() > 1e-12 || (ky - 1.0).abs() > 1e-12 {
                    s.size = (
                        (s.size.0 as f32 * kx).round() as i32,
                        (s.size.1 as f32 * ky).round() as i32,
                    );
                    for p in &mut s.points {
                        *p = ((p.0 as f32 * kx).round() as i32, (p.1 as f32 * ky).round() as i32);
                    }
                }
            }
            let now = canvas_bounds(layer, canvas);
            shift_position(layer, canvas, new[0] - now[0], new[1] - now[1]);
        }
    }
    // 롤·크롤: 보이는 레이어들(배경 여백 포함)을 모은 범위를 옮긴다.
    if g.roll.mode != design::RollMode::Off {
        let (_, u, d) = g.times(frame, rate);
        let extent = g
            .layers
            .iter()
            .filter(|l| l.enabled)
            .map(|l| {
                let mut b = canvas_bounds(l, canvas);
                if l.look.background {
                    let s = (tenths(l.transform.scale) / 100.0)
                        .abs()
                        .max((tenths(l.transform.scale_width) / 100.0).abs());
                    let pad = tenths(l.look.background_size) * s;
                    b = [b[0] - pad, b[1] - pad, b[2] + pad, b[3] + pad];
                }
                b
            })
            .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
        if let Some(extent) = extent {
            let (dx, dy) = design::roll_offset(&g.roll, u, d, (canvas.0 as f32, canvas.1 as f32), extent);
            for layer in &mut g.layers {
                shift_position(layer, canvas, dx, dy);
            }
        }
    }
    g
}

/// 그래픽을 그린 sRGB 스트레이트 RGBA(캔버스 크기). 숨긴 레이어는 그리지 않는다.
pub fn render(graphic: &Graphic) -> Vec<u8> {
    render_at(graphic, 0, FrameRate::new(30, 1).expect("a valid rate"))
}

/// 원본 프레임 `frame`(프레임 레이트 `rate`)에 보이는 그래픽을 그린 것.
pub fn render_at(graphic: &Graphic, frame: i64, rate: FrameRate) -> Vec<u8> {
    draw_layers(&resolved(graphic, frame, rate))
}

/// 시각을 맞춘 그래픽의 레이어들을 그린다.
fn draw_layers(graphic: &Graphic) -> Vec<u8> {
    let (w, h) = (graphic.width.max(1), graphic.height.max(1));
    let mut canvas = Canvas::new(w as usize, h as usize);
    for layer in graphic.layers.iter().filter(|l| l.enabled) {
        draw::draw(&mut canvas, &layer_spec(layer, (w, h)));
    }
    canvas.rgba8()
}

/// 움직이는 그래픽의 프레임 `range`(클립 시각, 프레임 레이트 `rate`)를 그림 파일로 작업 폴더에 쓴다. 이미 있는
/// 것은 건너뛰고, 여러 스레드로 나눠 그린다.
pub fn write_frames(
    graphic: &Graphic,
    rate: katarina_core::FrameRate,
    range: std::ops::Range<i64>,
) -> std::io::Result<()> {
    let frames: Vec<i64> = range.collect();
    if frames.is_empty() {
        return Ok(());
    }
    let _hold = crate::hdr::hold_files();
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(frames.len());
    let chunk = frames.len().div_ceil(threads);
    std::thread::scope(|scope| {
        let jobs: Vec<_> = frames
            .chunks(chunk)
            .map(|part| {
                scope.spawn(move || -> std::io::Result<()> {
                    for &f in part {
                        crate::hdr::write_lut(&graphic.frame_name(f), || {
                            let g = resolved(graphic, f, rate);
                            qoi(g.width.max(1), g.height.max(1), &draw_layers(&g))
                        })?;
                    }
                    Ok(())
                })
            })
            .collect();
        jobs.into_iter().try_for_each(|j| {
            j.join()
                .unwrap_or_else(|_| Err(std::io::Error::other("drawing a frame panicked")))
        })
    })
}

/// 그린 그림의 QOI 파일 내용(투명한 곳이 많아 아주 작다).
pub fn qoi_file(graphic: &Graphic) -> Vec<u8> {
    qoi(graphic.width.max(1), graphic.height.max(1), &render(graphic))
}

/// RGBA 그림을 QOI("Quite OK Image", FFmpeg가 읽는다)로: 같은 픽셀이 이어지면 한 바이트로 센다.
pub fn qoi(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(14 + rgba.len() / 8 + 8);
    out.extend_from_slice(b"qoif");
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&[4, 0]);
    let mut index = [[0u8; 4]; 64];
    let mut prev = [0u8, 0, 0, 255];
    let mut run = 0u8;
    let pixels = rgba.as_chunks::<4>().0;
    for (i, &px) in pixels.iter().enumerate() {
        if px == prev {
            run += 1;
            if run == 62 || i + 1 == pixels.len() {
                out.push(0xc0 | (run - 1));
                run = 0;
            }
            continue;
        }
        if run > 0 {
            out.push(0xc0 | (run - 1));
            run = 0;
        }
        let slot =
            ((usize::from(px[0]) * 3 + usize::from(px[1]) * 5 + usize::from(px[2]) * 7 + usize::from(px[3]) * 11) % 64)
                as u8;
        if index[usize::from(slot)] == px {
            out.push(slot);
        } else {
            index[usize::from(slot)] = px;
            if px[3] == prev[3] {
                let dr = px[0].wrapping_sub(prev[0]) as i8;
                let dg = px[1].wrapping_sub(prev[1]) as i8;
                let db = px[2].wrapping_sub(prev[2]) as i8;
                let (dr_dg, db_dg) = (dr.wrapping_sub(dg), db.wrapping_sub(dg));
                if (-2..=1).contains(&dr) && (-2..=1).contains(&dg) && (-2..=1).contains(&db) {
                    out.push(0x40 | (((dr + 2) as u8) << 4) | (((dg + 2) as u8) << 2) | ((db + 2) as u8));
                } else if (-32..=31).contains(&dg) && (-8..=7).contains(&dr_dg) && (-8..=7).contains(&db_dg) {
                    out.push(0x80 | ((dg + 32) as u8));
                    out.push((((dr_dg + 8) as u8) << 4) | ((db_dg + 8) as u8));
                } else {
                    out.extend_from_slice(&[0xfe, px[0], px[1], px[2]]);
                }
            } else {
                out.extend_from_slice(&[0xff, px[0], px[1], px[2], px[3]]);
            }
        }
        prev = px;
    }
    out.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use katarina_core::graphic::{ShapeLayer, TextLayer};

    #[test]
    fn layers_map_to_the_text_engine_like_filmcraft() {
        let mut layer = GraphicLayer::text(TextLayer {
            text: "Hi".into(),
            ..TextLayer::default()
        });
        layer.look.shadow = true;
        let spec = layer_spec(&layer, (1920, 1080));
        // 위치가 없으면 가운데, 그림자 135°는 오른쪽 아래로 거리 10.
        assert_eq!(spec.transform.apply((0.0, 0.0)), (960.0, 540.0));
        let sh = spec.look.shadow.unwrap();
        assert!(
            (sh.offset.0 - 7.071).abs() < 0.01 && (sh.offset.1 - 7.071).abs() < 0.01,
            "{sh:?}"
        );
        assert!((sh.color[3] - 0.75).abs() < 1e-6);
        let shape = GraphicLayer::shape(ShapeLayer::default());
        let g = Graphic::new(64, 36, vec![shape]);
        let rgba = render(&g);
        // 400×200 빨간 사각형이 64×36 캔버스를 다 덮는다.
        assert_eq!(&rgba[..4], &[217, 51, 64, 255]);
        let file = qoi_file(&g);
        assert!(file.starts_with(b"qoif") && file.len() < 64 * 36, "{}", file.len());
    }

    #[test]
    fn pins_and_character_colours_are_resolved_before_drawing() {
        use katarina_core::graphic_design::{CharStyle, Pin, PinTo, StyleRun};
        let mut text = GraphicLayer::text(TextLayer {
            text: "Hi there".into(),
            size: 400,
            runs: vec![StyleRun {
                start: 3,
                end: 8,
                style: CharStyle {
                    fill: Some([255, 0, 0, 255]),
                    ..CharStyle::default()
                },
            }],
            ..TextLayer::default()
        });
        text.uid = 1;
        text.transform.position = Some((200, 800));
        let canvas = (400, 120);
        let tb = canvas_bounds(&text, canvas);
        // 글자 둘레 10px 상자를 글자에 네 가장자리로 고정한다.
        let mut boxed = GraphicLayer::shape(ShapeLayer::default());
        boxed.uid = 2;
        boxed.pin = Some(Pin {
            to: PinTo::Layer(1),
            edges: [true; 4],
            offsets: [-100, -100, 100, 100],
        });
        boxed.look.fill_color = [0, 0, 255, 255];
        let g = Graphic::new(400, 120, vec![boxed, text]);
        let r = resolved(&g, 0, FrameRate::new(30, 1).unwrap());
        let bb = canvas_bounds(&r.layers[0], canvas);
        for k in 0..4 {
            let want = tb[k] + if k < 2 { -10.0 } else { 10.0 };
            assert!((bb[k] - want).abs() < 0.2, "edge {k}: {bb:?} vs {tb:?}");
        }
        let rgba = render(&g);
        let red = rgba.chunks(4).filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60).count();
        let white = rgba
            .chunks(4)
            .filter(|p| p[0] > 230 && p[1] > 230 && p[2] > 230)
            .count();
        let blue = rgba.chunks(4).filter(|p| p[2] > 200 && p[0] < 60).count();
        assert!(
            red > 50 && white > 20 && blue > 500,
            "red {red}, white {white}, blue {blue}"
        );
    }
}
