//! 오프라인 화면(FilmCraft `crates/render/src/offline.rs`, MIT/Apache-2.0): 파일이 없거나 오프라인으로 만든 항목의
//! 클립이 그림 대신 보이는 화면이다. 빗금이 있는 어두운 빨간 바탕, 가운데의 어두운 판, 경고 삼각형, 제목, 파일
//! 이름, 고치는 법. 소리는 무음이다.
//!
//! 그림은 그 항목의 영상 크기로 작업 폴더([`crate::hdr::lut_dir`])에 QOI로 그려 두고, 사진처럼 한 장을 되풀이해
//! 읽는다. 이름은 그래픽 그림과 같은 앞(`graphic-`)을 써서 한동안 쓰이지 않으면 함께 지워진다.

use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use katarina_core::MediaAsset;
use katarina_core::relink::file_name;
use katarina_i18n::t;
use katarina_text::draw::{self, Canvas, LayerSpec, Look};
use katarina_text::layout::TextStyle;
use katarina_text::raster::Affine;

/// 클립이 오프라인인 까닭(제목을 고른다).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Reason {
    /// 프로젝트가 아는 자리에 파일이 없다(옮겼거나 이름을 바꿨거나 드라이브가 빠졌다).
    Missing,
    /// 일부러 오프라인으로 만들었다(오프라인으로 만들기, 모두 오프라인).
    MadeOffline,
}

impl Reason {
    fn headline(self) -> &'static str {
        match self {
            Reason::Missing => t!("미디어를 찾을 수 없음"),
            Reason::MadeOffline => t!("미디어 오프라인"),
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Reason::Missing => t!("파일 ▸ 미디어 연결…로 다시 연결합니다"),
            Reason::MadeOffline => t!("미디어 연결…로 되돌립니다"),
        }
    }
}

/// 항목이 오프라인이면 그 까닭. 렌더 계획은 오프라인으로 만든 항목과 파일이 없던 항목을 오프라인으로 표시한다
/// ([`MediaAsset::as_offline`]). 파일이 지금 없으면 찾을 수 없다고 한다(오프라인으로 만들며 지운 파일도).
pub fn status(asset: &MediaAsset) -> Option<Reason> {
    match (asset.offline, asset.info.path.is_file()) {
        (false, _) => None,
        (true, true) => Some(Reason::MadeOffline),
        (true, false) => Some(Reason::Missing),
    }
}

/// 항목의 오프라인 화면을 (없으면) 그려 두고 그 파일 경로를 돌려준다. `size`는 항목의 영상 크기.
pub(crate) fn write_slate(asset: &MediaAsset, size: (u32, u32), reason: Reason) -> PathBuf {
    let name = file_name(&asset.info.path);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    name.hash(&mut h);
    // 글자는 지금 언어라 언어가 바뀌면 다시 그린다.
    reason.headline().hash(&mut h);
    reason.hint().hash(&mut h);
    let (w, hgt) = (size.0.max(1), size.1.max(1));
    let tag = match reason {
        Reason::Missing => "m",
        Reason::MadeOffline => "o",
    };
    let file = format!("graphic-offline1-{w}x{hgt}-{tag}-{:016x}.qoi", h.finish());
    if let Err(e) = crate::hdr::write_lut(&file, || crate::graphic::qoi(w, hgt, &slate((w, hgt), &name, reason))) {
        log::warn!("could not draw the offline slate: {e}");
    }
    crate::hdr::lut_dir().join(file)
}

const FIELD: [u8; 3] = [0x5c, 0x10, 0x16];
const STRIPE: [u8; 3] = [0x6e, 0x17, 0x1e];
/// 판(스트레이트 sRGB, 알파 0.93).
const PANEL: [f32; 4] = [0.06, 0.025, 0.03, 0.93];
const AMBER: [u8; 3] = [250, 184, 46];

/// `w`×`h`의 오프라인 화면(스트레이트 알파 sRGB RGBA, 불투명).
pub fn slate((w, h): (u32, u32), file_name: &str, reason: Reason) -> Vec<u8> {
    let (w, h) = (w.max(1) as usize, h.max(1) as usize);
    let period = (h as f32 / 9.0).max(4.0);
    let mut px = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            // 45° 빗금, 주기의 반만큼 넓다.
            let d = ((x + y) as f32 / period).fract();
            let c = if d < 0.5 { STRIPE } else { FIELD };
            px.extend_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
    let s = h as f32;
    // 가운데 판
    let (pw, ph) = ((w as f32 * 0.78).min(s * 1.9), s * 0.46);
    let (px0, py0) = ((w as f32 - pw) / 2.0, (s - ph) / 2.0);
    let panel = PANEL.map(|v| (v * 255.0).round() as u8);
    fill(
        &mut px,
        (w, h),
        |x, y| x >= px0 && x < px0 + pw && y >= py0 && y < py0 + ph,
        panel,
    );
    // 경고 삼각형과 느낌표(호박색 삼각형, 판 색의 안쪽, 호박색 막대와 점)
    let tri_h = s * 0.13;
    let (cx, ty0) = (w as f32 / 2.0, py0 + s * 0.045);
    let inside = |inset: f32| {
        let k = inset * 1.9;
        let (top, bottom) = (ty0 + k, ty0 + tri_h - inset);
        let half = tri_h * 0.62 - k * 0.9;
        move |x: f32, y: f32| y >= top && y <= bottom && (x - cx).abs() <= half * (y - top) / (bottom - top).max(1e-3)
    };
    let amber = [AMBER[0], AMBER[1], AMBER[2], 255];
    fill(&mut px, (w, h), inside(0.0), amber);
    fill(
        &mut px,
        (w, h),
        inside(tri_h * 0.11),
        [panel[0], panel[1], panel[2], 255],
    );
    let bar = (tri_h * 0.09).max(1.0);
    let column = |x: f32| (x - cx).abs() <= bar / 2.0;
    fill(
        &mut px,
        (w, h),
        |x, y| column(x) && y >= ty0 + tri_h * 0.36 && y <= ty0 + tri_h * 0.70,
        amber,
    );
    fill(
        &mut px,
        (w, h),
        |x, y| column(x) && y >= ty0 + tri_h * 0.76 && y <= ty0 + tri_h * 0.76 + bar,
        amber,
    );
    // 글자
    let max_w = pw * 0.94;
    let text = |px: &mut Vec<u8>, line: &str, style: &str, base: f32, size: f32, color: [f32; 3]| {
        write(
            px,
            (w, h),
            line,
            style,
            (cx, ty0 + tri_h + s * base),
            size,
            color,
            max_w,
        )
    };
    text(&mut px, reason.headline(), "Bold", 0.085, s * 0.062, [1.0, 1.0, 1.0]);
    if !file_name.is_empty() {
        text(&mut px, file_name, "Regular", 0.15, s * 0.036, [1.0, 0.80, 0.80]);
    }
    text(&mut px, reason.hint(), "Regular", 0.205, s * 0.028, [0.85, 0.72, 0.72]);
    px
}

/// 픽셀 가운데가 `inside`인 곳을 `color`(스트레이트 알파)로 덮는다.
fn fill(px: &mut [u8], (w, h): (usize, usize), inside: impl Fn(f32, f32) -> bool, color: [u8; 4]) {
    let a = u32::from(color[3]);
    for y in 0..h {
        for x in 0..w {
            if !inside(x as f32 + 0.5, y as f32 + 0.5) {
                continue;
            }
            let at = (y * w + x) * 4;
            for k in 0..3 {
                px[at + k] = ((u32::from(color[k]) * a + u32::from(px[at + k]) * (255 - a) + 127) / 255) as u8;
            }
        }
    }
}

/// 한 줄을 가운데 맞춰 기준선이 `at.1`에 오게 그린다. `max_w`보다 넓으면 줄인다. 너무 작으면 그리지 않는다.
#[allow(clippy::too_many_arguments)]
fn write(
    px: &mut [u8],
    (w, h): (usize, usize),
    line: &str,
    style: &str,
    at: (f32, f32),
    size: f32,
    color: [f32; 3],
    max_w: f32,
) {
    if size < 3.0 {
        return;
    }
    let content = |size: f32| draw::Content::Text {
        text: line.to_string(),
        style: TextStyle {
            size,
            style: style.into(),
            ..TextStyle::default()
        },
        para: Default::default(),
        runs: Vec::new(),
    };
    let mut c = content(size);
    let [x0, _, x1, _] = draw::bounds(&c);
    if x1 - x0 > max_w && x1 > x0 {
        c = content(size * max_w / (x1 - x0));
    }
    let [x0, y0, x1, y1] = draw::bounds(&c);
    let (cw, ch) = ((x1 - x0).ceil() as usize + 4, (y1 - y0).ceil() as usize + 4);
    let mut canvas = Canvas::new(cw.max(1), ch.max(1));
    draw::draw(
        &mut canvas,
        &LayerSpec {
            content: c,
            look: Look {
                fill: Some([color[0], color[1], color[2], 1.0]),
                ..Look::default()
            },
            transform: Affine::translate(2.0 - x0, 2.0 - y0),
            opacity: 1.0,
        },
    );
    let glyphs = canvas.rgba8();
    // 레이아웃의 원점(첫 줄 기준선)이 캔버스의 (2 - x0, 2 - y0)에 있다.
    let left = (at.0 - (x1 - x0) / 2.0).round() as i64 - 2;
    let top = (at.1 + y0).round() as i64 - 2;
    for y in 0..ch {
        for x in 0..cw {
            let (tx, ty) = (x as i64 + left, y as i64 + top);
            if tx < 0 || ty < 0 || tx >= w as i64 || ty >= h as i64 {
                continue;
            }
            let src = &glyphs[(y * cw + x) * 4..(y * cw + x) * 4 + 4];
            let a = u32::from(src[3]);
            let at = (ty as usize * w + tx as usize) * 4;
            for k in 0..3 {
                px[at + k] = ((u32::from(src[k]) * a + u32::from(px[at + k]) * (255 - a) + 127) / 255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_slate_is_red_with_a_dark_panel_and_white_text() {
        let (w, h) = (320, 180);
        let px = slate((w, h), "해변.mp4", Reason::Missing);
        assert_eq!(px.len(), (w * h * 4) as usize);
        let at = |x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2]]
        };
        // 모서리는 빨간 바탕(빗금 두 색 가운데 하나).
        assert!([FIELD, STRIPE].contains(&at(0, 0)));
        // 판 안의 빈 곳은 어둡다.
        let [r, g, b] = at(w / 2 - 100, h / 2 + 30);
        assert!(r < 40 && g < 20 && b < 20, "{r} {g} {b}");
        // 제목 줄에 흰 글자가 있다.
        let title = (ty(h) as u32 - 12..ty(h) as u32 + 2)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .filter(|&(x, y)| at(x, y).iter().all(|&v| v > 200))
            .count();
        assert!(title > 20, "white headline pixels: {title}");
    }

    /// 제목의 기준선.
    fn ty(h: u32) -> f32 {
        let s = h as f32;
        (s - s * 0.46) / 2.0 + s * 0.045 + s * 0.13 + s * 0.085
    }
}
