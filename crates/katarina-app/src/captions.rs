//! 자막 그리기(FilmCraft `crates/captions/src/burn.rs`와 같다). 프로그램 모니터의 미리보기와 내보내기 번인이 같은
//! 그림을 쓴다: 글자 엔진([`katarina_text`])으로 화면 크기에 맞춰 그린다.
//!
//! 자막 트랙마다 스타일([`CaptionStyle`])이 있다. 크기는 1080줄 화면 기준이고 화면 높이에 비례한다.
//!
//! ```text
//!  위(Top)      ─ 여백 ─┐
//!                      ┌──────────────┐  ← 줄마다 상자(가로 여백 0.3 × 크기)
//!  가운데(Middle)       │  한 줄 자막   │
//!                      └──────────────┘
//!  아래(Bottom) ─ 여백 ─┘   줄 높이 = 크기 × 줄 간격, 화면 너비의 90 %에서 낱말 단위로 줄바꿈
//! ```
//!
//! 여러 트랙이 함께 보이면 마지막 트랙부터 그려 C1이 맨 위에 온다. 그리는 순서는 상자, 외곽선, 글자다.

use std::hash::{Hash, Hasher};

use eframe::egui::{self, Color32, Painter, Rect, TextureOptions, pos2, vec2};
use katarina_core::{CaptionAlign, CaptionAnchor, CaptionStyle};
use katarina_text::draw::{self, Canvas, Content, LayerSpec, Look, Stroke};
use katarina_text::layout::{self, ParagraphStyle, TextStyle};
use katarina_text::mask::StrokeKind;
use katarina_text::raster::Affine;

/// 번인할 자막 그림: 화면에서 왼쪽 위 자리와 크기, 스트레이트 알파 RGBA.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Burned {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

fn colour(c: [u8; 4]) -> [f32; 4] {
    c.map(|v| f32::from(v) / 255.0)
}

/// 자막 한 줄을 그릴 자리.
struct LineSpot {
    text: String,
    style: TextStyle,
    x: f32,
    baseline: f32,
    /// 상자 `[x0, y0, x1, y1]`(없으면 `None`).
    background: Option<[f32; 4]>,
    fill: [f32; 4],
    background_color: [f32; 4],
    outline: Option<(f32, [f32; 4])>,
}

fn text_style(style: &CaptionStyle, px: f32) -> TextStyle {
    TextStyle {
        family: if style.font.is_empty() {
            "Inter".into()
        } else {
            style.font.clone()
        },
        style: if style.font_style.is_empty() {
            "SemiBold".into()
        } else {
            style.font_style.clone()
        },
        size: px,
        ..TextStyle::default()
    }
}

/// 한 줄의 너비.
fn width_of(text: &str, style: &TextStyle) -> f32 {
    let l = layout::layout(text, style, &ParagraphStyle::default());
    l.bounds[2] - l.bounds[0]
}

/// 빈칸에서 낱말 단위로 `max` 너비에 맞춰 줄을 나눈다(줄바꿈 문자도 따른다).
fn wrap(text: &str, style: &TextStyle, max: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut current = String::new();
        for word in paragraph.split(' ') {
            let candidate = if current.is_empty() {
                word.to_string()
            } else {
                format!("{current} {word}")
            };
            if !current.is_empty() && width_of(&candidate, style) > max {
                lines.push(std::mem::take(&mut current));
                current = word.to_string();
            } else {
                current = candidate;
            }
        }
        lines.push(current);
    }
    lines
}

/// `width × height` 화면에서 보이는 자막들(C1부터)의 줄 자리.
fn spots(items: &[(String, CaptionStyle)], width: u32, height: u32) -> Vec<LineSpot> {
    let (w, h) = (width as f32, height as f32);
    let scale = h / 1080.0;
    let mut out = Vec::new();
    // 마지막 트랙부터 그려 C1이 위에 온다.
    for (text, style) in items.iter().rev() {
        let px = ((style.size as f32 / 10.0).clamp(4.0, 256.0) * scale).clamp(4.0, h.max(4.0));
        let ts = text_style(style, px);
        let lines = wrap(text, &ts, 0.9 * w);
        let lh = px * (style.line_spacing as f32 / 100.0).clamp(0.8, 4.0);
        let pad_x = (0.3 * px).round();
        let block = lh * lines.len() as f32;
        let margin = (style.margin as f32 / 1000.0).clamp(0.0, 0.45) * h;
        let top = match style.anchor {
            CaptionAnchor::Top => margin,
            CaptionAnchor::Middle => (h - block) / 2.0,
            CaptionAnchor::Bottom => h - margin - block,
        }
        .max(0.0)
        .round();
        let side = 0.05 * w;
        let first = layout::layout("Ag", &ts, &ParagraphStyle::default());
        let (asc, desc) = first
            .lines
            .first()
            .map_or((px * 0.8, px * 0.2), |l| (l.ascent, l.descent));
        for (k, line) in lines.into_iter().enumerate() {
            let lw = width_of(&line, &ts);
            let x = match style.align {
                CaptionAlign::Left => side + pad_x,
                CaptionAlign::Right => w - side - pad_x - lw,
                CaptionAlign::Center => (w - lw) / 2.0,
            };
            let line_top = top + lh * k as f32;
            let baseline = (line_top + (lh - (asc + desc)) / 2.0 + asc).round();
            let outline = (style.outline as f32 / 10.0 * scale).clamp(0.0, 64.0);
            out.push(LineSpot {
                background: (style.background && !line.trim().is_empty()).then_some([
                    x - pad_x,
                    line_top,
                    x + lw + pad_x,
                    line_top + lh,
                ]),
                text: line,
                style: ts.clone(),
                x,
                baseline,
                fill: colour(style.color),
                background_color: colour(style.background_color),
                outline: (outline > 0.0).then_some((outline, colour(style.outline_color))),
            });
        }
    }
    out
}

/// 보이는 자막들을 `width × height` 화면에 그린 그림 하나(자막이 없으면 `None`).
pub fn burn(items: &[(String, CaptionStyle)], width: u32, height: u32) -> Option<Burned> {
    if items.is_empty() || width == 0 || height == 0 {
        return None;
    }
    let spots = spots(items, width, height);
    // 그릴 범위: 상자들과 글자 줄(외곽선과 여유 포함).
    let mut b = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
    let mut grow = |r: [f32; 4]| {
        b[0] = b[0].min(r[0]);
        b[1] = b[1].min(r[1]);
        b[2] = b[2].max(r[2]);
        b[3] = b[3].max(r[3]);
    };
    for s in &spots {
        if let Some(r) = s.background {
            grow(r);
        }
        let l = layout::layout(&s.text, &s.style, &ParagraphStyle::default());
        let extra = s.outline.map_or(0.0, |o| o.0) + 0.35 * s.style.size + 2.0;
        grow([
            s.x + l.bounds[0] - extra,
            s.baseline + l.bounds[1] - extra,
            s.x + l.bounds[2] + extra,
            s.baseline + l.bounds[3] + extra,
        ]);
    }
    let x0 = b[0].floor().max(0.0) as i32;
    let y0 = b[1].floor().max(0.0) as i32;
    let x1 = (b[2].ceil() as i32).min(width as i32);
    let y1 = (b[3].ceil() as i32).min(height as i32);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let (cw, ch) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let mut canvas = Canvas::new(cw, ch);
    let shift = |x: f32, y: f32| Affine::translate(x - x0 as f32, y - y0 as f32);
    // 상자 먼저, 그다음 글자(외곽선과 칠).
    for s in &spots {
        if let Some(r) = s.background {
            draw::draw(
                &mut canvas,
                &LayerSpec {
                    content: Content::Rectangle {
                        size: (r[2] - r[0], r[3] - r[1]),
                        radius: 0.0,
                    },
                    look: Look {
                        fill: Some(s.background_color),
                        ..Look::default()
                    },
                    transform: shift((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0),
                    opacity: 1.0,
                },
            );
        }
    }
    for s in &spots {
        draw::draw(
            &mut canvas,
            &LayerSpec {
                content: Content::Text {
                    text: s.text.clone(),
                    style: s.style.clone(),
                    para: ParagraphStyle::default(),
                },
                look: Look {
                    fill: Some(s.fill),
                    strokes: s
                        .outline
                        .map(|(width, color)| Stroke {
                            color,
                            width,
                            kind: StrokeKind::Outer,
                        })
                        .into_iter()
                        .collect(),
                    ..Look::default()
                },
                transform: shift(s.x, s.baseline),
                opacity: 1.0,
            },
        );
    }
    Some(Burned {
        x: x0 as u32,
        y: y0 as u32,
        width: cw as u32,
        height: ch as u32,
        rgba: canvas.rgba8(),
    })
}

/// 미리보기의 자막 그림(그린 것과 그 열쇠).
#[derive(Clone)]
struct Preview {
    key: u64,
    image: Option<(egui::TextureHandle, Rect)>,
}

/// 미리보기: 영상이 그려진 사각형 `frame` 위에 보이는 자막들(C1부터)을 그린다. 화면 픽셀 크기로 그려 두고 자막이나
/// 크기가 바뀔 때만 다시 그린다.
pub fn paint(painter: &Painter, frame: Rect, items: &[(String, CaptionStyle)]) {
    if items.is_empty() || frame.height() < 8.0 {
        return;
    }
    let ctx = painter.ctx();
    let ppp = ctx.pixels_per_point();
    let (w, h) = (
        (frame.width() * ppp).round() as u32,
        (frame.height() * ppp).round() as u32,
    );
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (items, w, h).hash(&mut hasher);
    let key = hasher.finish();
    let id = egui::Id::unique("caption-preview");
    let cached: Option<Preview> = ctx.data(|d| d.get_temp(id));
    let preview = match cached {
        Some(p) if p.key == key => p,
        old => {
            let image = burn(items, w, h).map(|b| {
                let pixels = egui::ColorImage::from_rgba_unmultiplied([b.width as usize, b.height as usize], &b.rgba);
                let texture = match old.and_then(|p| p.image) {
                    Some((mut t, _)) => {
                        t.set(pixels, TextureOptions::LINEAR);
                        t
                    }
                    None => ctx.load_texture("caption-preview", pixels, TextureOptions::LINEAR),
                };
                let at = Rect::from_min_size(
                    pos2(b.x as f32 / ppp, b.y as f32 / ppp),
                    vec2(b.width as f32 / ppp, b.height as f32 / ppp),
                );
                (texture, at)
            });
            let p = Preview { key, image };
            ctx.data_mut(|d| d.insert_temp(id, p.clone()));
            p
        }
    };
    if let Some((texture, at)) = &preview.image {
        painter.image(
            texture.id(),
            at.translate(frame.min.to_vec2()),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn white_box() -> CaptionStyle {
        CaptionStyle::default()
    }

    #[test]
    fn a_caption_burns_white_glyphs_on_a_translucent_box_at_the_bottom_centre() {
        let b = burn(&[("Hello".into(), white_box())], 1920, 1080).unwrap();
        let px = |x: u32, y: u32| &b.rgba[((y * b.width + x) * 4) as usize..((y * b.width + x) * 4 + 4) as usize];
        // 상자(알파 191의 검정)의 아래 끝은 화면 아래에서 8 %(86px) 위, 가운데.
        let rows: Vec<u32> = (0..b.height)
            .filter(|&y| (0..b.width).any(|x| px(x, y)[3] == 191))
            .collect();
        let (left, right) = (
            (0..b.width).find(|&x| px(x, rows[0])[3] == 191).unwrap(),
            (0..b.width).rev().find(|&x| px(x, rows[0])[3] == 191).unwrap(),
        );
        let bottom = b.y + rows.last().unwrap() + 1;
        assert!(
            ((1080 - bottom) as i32 - 86).abs() <= 2,
            "bottom margin {}",
            1080 - bottom
        );
        let cx = b.x + (left + right).div_ceil(2);
        assert!((cx as i32 - 960).abs() <= 2, "centred {cx}");
        let white = b.rgba.chunks(4).filter(|p| p[0] > 240 && p[3] == 255).count();
        assert!(white > 200, "{white}");
    }

    #[test]
    fn styles_move_resize_outline_and_wrap() {
        let top = CaptionStyle {
            anchor: CaptionAnchor::Top,
            align: CaptionAlign::Left,
            background: false,
            outline: 40,
            size: 1080,
            ..CaptionStyle::default()
        };
        let b = burn(&[("Top left".into(), top)], 1920, 1080).unwrap();
        assert!(b.y < 120 && b.x < 160, "{} {}", b.x, b.y);
        // 외곽선(검정)이 있다.
        let dark = b.rgba.chunks(4).filter(|p| p[0] < 20 && p[3] > 200).count();
        assert!(dark > 200, "{dark}");
        // 긴 줄은 화면 너비의 90 %에서 줄을 바꾼다.
        let long = "word ".repeat(60);
        let wrapped = burn(&[(long, CaptionStyle::default())], 1920, 1080).unwrap();
        assert!(
            wrapped.width <= 1920 * 95 / 100 && wrapped.height > 120,
            "{} {}",
            wrapped.width,
            wrapped.height
        );
    }
}
