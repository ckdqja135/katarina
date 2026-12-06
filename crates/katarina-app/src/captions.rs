//! 자막 모양과 그리기.
//!
//! 프로그램 모니터의 미리보기(egui 그리기)와 내보내기 번인(CPU로 그린 RGBA)이 같은 글꼴·크기·배치를
//! 쓴다. 모양은 FilmCraft의 기본 자막 스타일(`crates/project/src/caption.rs`)과 같다: 1080줄 화면에서
//! 54px, 흰 글자, 알파 191의 검은 배경, 아래 가운데, 아래 여백 8%, 줄 간격 1.25. 글꼴은 Inter와 같은
//! 라틴 글자에 한글이 들어 있는 Pretendard SemiBold다. 여러 자막 트랙이 함께 보이면 C1을 맨 아래에
//! 두고 위로 쌓는다.

use std::sync::Arc;

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{
    Align, Color32, FontData, FontDefinitions, FontFamily, FontId, Painter, Pos2, Rect, Vec2, pos2, vec2,
};
use eframe::epaint::text::{Fonts, TextOptions};

/// 자막 글꼴 묶음 이름.
const FAMILY: &str = "caption";
/// 글자 색과 배경색(FilmCraft 기본값).
const TEXT: Color32 = Color32::WHITE;
const BACKGROUND: [u8; 4] = [0, 0, 0, 191];

/// 자막 글꼴을 글꼴 목록에 넣는다(미리보기와 번인이 같은 글꼴을 쓴다).
pub fn add_font(defs: &mut FontDefinitions) {
    defs.font_data.insert(
        "pretendard-semibold".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/fonts/Pretendard-SemiBold.otf"
        ))),
    );
    defs.families
        .insert(FontFamily::Name(FAMILY.into()), vec!["pretendard-semibold".into()]);
}

/// `width × height` 화면에서의 자막 배치.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    /// 글자 크기.
    size: f32,
    /// 배경 칸의 안쪽 여백(가로, 세로).
    pad: Vec2,
    /// 화면 아래에서 맨 아래 자막 칸까지.
    bottom: f32,
    /// 줄을 바꾸는 너비.
    wrap: f32,
}

fn look(width: f32, height: f32) -> Look {
    let size = 54.0 * height / 1080.0;
    Look {
        size,
        pad: vec2(size * 0.4, size * 0.15),
        bottom: height * 0.08,
        wrap: width * 0.84,
    }
}

fn job(text: &str, look: &Look) -> LayoutJob {
    let mut job = LayoutJob::simple(
        text.to_string(),
        FontId::new(look.size, FontFamily::Name(FAMILY.into())),
        TEXT,
        look.wrap,
    );
    job.halign = Align::Center;
    if let Some(section) = job.sections.first_mut() {
        section.format = TextFormat {
            line_height: Some(look.size * 1.25),
            ..section.format.clone()
        };
    }
    job
}

/// 배경 칸들: 아래에서 위로 쌓은 (칸, 글을 놓을 자리). `size`는 글 덩어리 크기.
fn stack(frame: Rect, look: &Look, sizes: &[Vec2]) -> Vec<(Rect, Pos2)> {
    let mut bottom = frame.bottom() - look.bottom;
    sizes
        .iter()
        .map(|size| {
            let block = Rect::from_min_max(
                pos2(
                    frame.center().x - size.x / 2.0 - look.pad.x,
                    bottom - size.y - 2.0 * look.pad.y,
                ),
                pos2(frame.center().x + size.x / 2.0 + look.pad.x, bottom),
            );
            bottom = block.top() - look.pad.y;
            // 가운데 맞춤 글은 x = 0이 가운데다.
            (block, pos2(frame.center().x, block.top() + look.pad.y))
        })
        .collect()
}

/// 미리보기: 영상이 그려진 사각형 `frame` 위에 자막들(C1부터)을 그린다.
pub fn paint(painter: &Painter, frame: Rect, texts: &[&str]) {
    if texts.is_empty() || frame.height() < 8.0 {
        return;
    }
    let look = look(frame.width(), frame.height());
    let galleys: Vec<_> = texts.iter().map(|t| painter.layout_job(job(t, &look))).collect();
    let sizes: Vec<Vec2> = galleys.iter().map(|g| g.rect.size()).collect();
    let p = painter.with_clip_rect(frame);
    let [r, g, b, a] = BACKGROUND;
    for (galley, (block, at)) in galleys.into_iter().zip(stack(frame, &look, &sizes)) {
        p.rect_filled(block, 0.0, Color32::from_rgba_unmultiplied(r, g, b, a));
        p.galley(at, galley, TEXT);
    }
}

/// 번인할 자막 그림: 화면에서 왼쪽 위 자리와 크기, 스트레이트 알파 RGBA.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Burned {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// 번인용 자막 그리기. 글꼴을 한 번 읽어 여러 자막에 쓴다.
pub struct Burner {
    fonts: Fonts,
}

impl Default for Burner {
    fn default() -> Self {
        let mut defs = FontDefinitions::empty();
        add_font(&mut defs);
        Self {
            fonts: Fonts::new(TextOptions::default(), defs),
        }
    }
}

impl Burner {
    /// `width × height` 영상에 함께 보이는 자막들(C1부터)을 그린다. 미리보기와 같은 배치다.
    pub fn burn(&mut self, texts: &[&str], width: u32, height: u32) -> Vec<Burned> {
        let frame = Rect::from_min_size(Pos2::ZERO, vec2(width as f32, height as f32));
        let look = look(frame.width(), frame.height());
        let mut view = self.fonts.with_pixels_per_point(1.0);
        let galleys: Vec<_> = texts.iter().map(|t| view.layout_job(job(t, &look))).collect();
        // 글자는 배치할 때 아틀라스에 그려지므로 배치한 뒤에 아틀라스를 읽는다.
        let atlas = view.image();
        let sizes: Vec<Vec2> = galleys.iter().map(|g| g.rect.size()).collect();
        let [br, bg, bb, ba] = BACKGROUND;
        let mut out = Vec::new();
        for (galley, (block, at)) in galleys.iter().zip(stack(frame, &look, &sizes)) {
            let block = block.round().intersect(frame);
            let (x0, y0) = (block.left() as i64, block.top() as i64);
            let (w, h) = (block.width() as i64, block.height() as i64);
            if w <= 0 || h <= 0 {
                continue;
            }
            let mut rgba = [br, bg, bb, ba].repeat((w * h) as usize);
            for row in &galley.rows {
                for glyph in &row.glyphs {
                    let uv = glyph.uv_rect;
                    if uv.is_nothing() {
                        continue;
                    }
                    let left_top = at + row.pos.to_vec2() + glyph.pos.to_vec2() + uv.offset;
                    let (gx, gy) = (left_top.x.round() as i64 - x0, left_top.y.round() as i64 - y0);
                    for v in uv.min[1]..uv.max[1] {
                        for u in uv.min[0]..uv.max[0] {
                            let (x, y) = (gx + i64::from(u - uv.min[0]), gy + i64::from(v - uv.min[1]));
                            if x < 0 || y < 0 || x >= w || y >= h {
                                continue;
                            }
                            let cover = f32::from(atlas[(usize::from(u), usize::from(v))].a()) / 255.0;
                            let i = ((y * w + x) * 4) as usize;
                            // 흰 글자를 반투명 검은 배경 위에 얹는다(스트레이트 알파).
                            let under = f32::from(rgba[i + 3]) / 255.0;
                            let alpha = cover + under * (1.0 - cover);
                            for c in 0..3 {
                                let below = f32::from(rgba[i + c]) / 255.0 * under * (1.0 - cover);
                                let color = (cover + below) / alpha.max(f32::EPSILON);
                                rgba[i + c] = (color * 255.0).round().clamp(0.0, 255.0) as u8;
                            }
                            rgba[i + 3] = (alpha * 255.0).round() as u8;
                        }
                    }
                }
            }
            out.push(Burned {
                x: x0 as u32,
                y: y0 as u32,
                width: w as u32,
                height: h as u32,
                rgba,
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_caption_burns_white_glyphs_on_a_translucent_box_at_the_bottom_centre() {
        let mut burner = Burner::default();
        let burned = burner.burn(&["안녕하세요 Hello"], 1920, 1080);
        assert_eq!(burned.len(), 1);
        let b = &burned[0];
        // 가운데, 아래 여백 8%(86px) 위.
        let centre = b.x + b.width / 2;
        assert!((centre as i64 - 960).abs() <= 1, "{b:?}");
        assert_eq!(b.y + b.height, 1080 - 86);
        assert!(
            b.width > 300 && b.height > 54 && b.height < 120,
            "{}x{}",
            b.width,
            b.height
        );
        // 배경은 알파 191의 검정이고, 글자 자리에는 흰 픽셀이 있다.
        let pixels: Vec<&[u8]> = b.rgba.chunks(4).collect();
        assert_eq!(pixels[0], [0, 0, 0, 191]);
        let white = pixels.iter().filter(|p| p[0] > 240 && p[3] == 255).count();
        assert!(white > 500, "{white} white pixels");
    }

    #[test]
    fn captions_of_two_tracks_stack_upwards_and_long_lines_wrap() {
        let mut burner = Burner::default();
        let long = "아주 긴 자막은 화면 너비의 84%에서 줄을 바꾸어 두 줄이나 세 줄로 나뉘어 보여야 합니다 정말로요";
        let burned = burner.burn(&[long, "위"], 1280, 720);
        assert_eq!(burned.len(), 2);
        let (first, second) = (&burned[0], &burned[1]);
        assert!(first.width <= (1280.0 * 0.84 + 60.0) as u32, "{}", first.width);
        assert!(first.height > 2 * 36, "wrapped into several lines: {}", first.height);
        assert!(second.y + second.height <= first.y, "C2 sits above C1");
    }
}
