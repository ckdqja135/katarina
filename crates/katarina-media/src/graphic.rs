//! 그래픽 클립 그리기: 코어의 레이어([`katarina_core::graphic`])를 글자 엔진의 레이어([`katarina_text::draw`])로
//! 바꿔 캔버스에 그린다. FilmCraft(`crates/project/src/graphic.rs`의 `eval_layer`)와 같은 값 계산이다.
//!
//! 그린 그림은 압축하지 않은 RGBA PAM 파일로 작업 폴더에 둔다([`write`]). 렌더 계획은 그 파일을 사진처럼
//! 읽는다([`katarina_core::Graphic::file_name`]).

use katarina_core::graphic::{self as g, Content, FillKind, Graphic, GraphicLayer, ShapeKind, StrokeKind};
use katarina_text::draw::{self, Background, Canvas, Gradient, LayerSpec, Look, Shadow, Stroke};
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

/// 레이어의 내용(레이어 공간).
pub fn content(layer: &GraphicLayer) -> draw::Content {
    match &layer.content {
        Content::Text(t) => {
            let boxed = t.box_width > 0 && !t.vertical;
            draw::Content::Text {
                text: t.text.clone(),
                style: TextStyle {
                    family: t.font.clone(),
                    style: t.font_style.clone(),
                    size: tenths(t.size).max(0.1),
                    tracking: tenths(t.tracking),
                    kerning: t.kerning,
                    ligatures: t.ligatures,
                    baseline_shift: tenths(t.baseline_shift),
                    faux_bold: t.faux_bold,
                    faux_italic: t.faux_italic,
                    caps: match t.caps {
                        g::Caps::Normal => Caps::Normal,
                        g::Caps::All => Caps::All,
                        g::Caps::Small => Caps::Small,
                    },
                    underline: t.underline,
                    strikethrough: t.strikethrough,
                },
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
    let stroke = |s: &g::StrokeStyle| {
        let width = tenths(s.width).clamp(0.0, 1000.0);
        (s.on && width > 0.0).then(|| Stroke {
            color: colour(s.color),
            width,
            kind: match s.kind {
                StrokeKind::Outer => mask::StrokeKind::Outer,
                StrokeKind::Center => mask::StrokeKind::Center,
                StrokeKind::Inner => mask::StrokeKind::Inner,
            },
        })
    };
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
        strokes: [stroke(&l.stroke), stroke(&l.stroke2)].into_iter().flatten().collect(),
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

/// 그래픽을 그린 sRGB 스트레이트 RGBA(캔버스 크기). 숨긴 레이어는 그리지 않는다.
pub fn render(graphic: &Graphic) -> Vec<u8> {
    let (w, h) = (graphic.width.max(1), graphic.height.max(1));
    let mut canvas = Canvas::new(w as usize, h as usize);
    for layer in graphic.layers.iter().filter(|l| l.enabled) {
        draw::draw(&mut canvas, &layer_spec(layer, (w, h)));
    }
    canvas.rgba8()
}

/// 그린 그림의 PAM 파일 내용.
pub fn pam(graphic: &Graphic) -> Vec<u8> {
    let (w, h) = (graphic.width.max(1), graphic.height.max(1));
    let mut out = format!("P7\nWIDTH {w}\nHEIGHT {h}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n").into_bytes();
    out.extend(render(graphic));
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
        let g = Graphic {
            width: 64,
            height: 36,
            layers: vec![shape],
        };
        let rgba = render(&g);
        // 400×200 빨간 사각형이 64×36 캔버스를 다 덮는다.
        assert_eq!(&rgba[..4], &[217, 51, 64, 255]);
        assert!(pam(&g).starts_with(b"P7\nWIDTH 64\n"));
    }
}
