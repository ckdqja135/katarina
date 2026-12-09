//! 그림을 그려 쓰는 합성 항목(FilmCraft `crates/media/src/generators.rs`의 `bars`와 `leader`): 컬러 바 한 장과 범용
//! 카운트다운 리더의 프레임들을 QOI 그림으로 작업 폴더([`crate::hdr::lut_dir`])에 쓴다. FFmpeg가 그 폴더에서 읽는다.
//!
//! 이름은 그래픽 그림과 같은 앞(`graphic-`)을 써서 한동안 쓰이지 않으면 함께 지워진다. 그림을 바꾸면 이름의 판
//! 번호를 올린다(남아 있는 옛 그림을 읽지 않게).

use std::f64::consts::TAU;

use katarina_core::FrameRate;
use katarina_text::draw::{self, Canvas, LayerSpec, Look};
use katarina_text::layout::TextStyle;
use katarina_text::raster::Affine;

/// 컬러 바 그림 파일의 이름.
pub(crate) fn bars_name((w, h): (u32, u32)) -> String {
    format!("graphic-bars1-{w}x{h}.qoi")
}

/// 리더 프레임 그림 파일 이름의 틀(FFmpeg의 이미지 순서 입력).
pub(crate) fn leader_pattern((w, h): (u32, u32), rate: FrameRate) -> String {
    format!("graphic-leader1-{w}x{h}-{}-{}-%06d.qoi", rate.num(), rate.den())
}

fn leader_name((w, h): (u32, u32), rate: FrameRate, frame: i64) -> String {
    format!("graphic-leader1-{w}x{h}-{}-{}-{frame:06}.qoi", rate.num(), rate.den())
}

/// 컬러 바 그림을 쓴다(이미 있으면 그대로 둔다).
pub(crate) fn write_bars(size: (u32, u32)) -> std::io::Result<()> {
    crate::hdr::write_lut(&bars_name(size), || {
        crate::graphic::qoi(size.0.max(1), size.1.max(1), &bars(size))
    })
}

/// 리더의 프레임 `range`(프레임 레이트 `rate`)를 쓴다. 이미 있는 것은 건너뛰고, 여러 스레드로 나눠 그린다.
pub(crate) fn write_leader(size: (u32, u32), rate: FrameRate, range: std::ops::Range<i64>) -> std::io::Result<()> {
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
                        crate::hdr::write_lut(&leader_name(size, rate, f), || {
                            crate::graphic::qoi(size.0.max(1), size.1.max(1), &leader(size, rate, f))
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

/// SMPTE RP 219 모양의 HD 컬러 바(FilmCraft와 같다): 75% 바와 40% 회색 옆 칸, 그 아래 100% 흰색 줄, 계조 줄,
/// PLUGE 줄. 스트레이트 알파 sRGB RGBA.
pub(crate) fn bars((w, h): (u32, u32)) -> Vec<u8> {
    let (w, h) = (w.max(1) as usize, h.max(1) as usize);
    let g40 = [104, 104, 104];
    let bars75: [[u8; 3]; 7] = [
        [191, 191, 191],
        [191, 191, 0],
        [0, 191, 191],
        [0, 191, 0],
        [191, 0, 191],
        [191, 0, 0],
        [0, 0, 191],
    ];
    let side = w / 8;
    let inner = (w - 2 * side).max(1);
    let bw = inner as f32 / 7.0;
    let r1 = h * 7 / 12;
    let r2 = r1 + h / 12;
    let r3 = r2 + h / 12;
    let mut px = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let edge = x < side || x >= w - side;
            let c: [u8; 3] = if y < r1 {
                if edge {
                    g40
                } else {
                    bars75[(((x - side) as f32 / bw) as usize).min(6)]
                }
            } else if y < r2 {
                if x < side {
                    [0, 255, 255]
                } else if x >= w - side {
                    [0, 0, 255]
                } else if x < side + bw as usize {
                    [235, 235, 235]
                } else {
                    [191, 191, 191]
                }
            } else if y < r3 {
                if x < side {
                    [255, 255, 0]
                } else if x >= w - side {
                    [255, 0, 0]
                } else {
                    let v = ((x - side) as f32 / inner as f32 * 255.0) as u8;
                    [v, v, v]
                }
            } else {
                let at = x as f32 / w as f32;
                let v = match at {
                    a if a < 0.125 => 38,
                    a if a < 0.3 => 0,
                    a if a < 0.5 => 255,
                    a if a < 0.65 => 0,
                    a if a < 0.68 => 5,
                    a if a < 0.71 => 0,
                    a if a < 0.74 => 10,
                    a if a < 0.875 => 0,
                    _ => 38,
                };
                [v, v, v]
            };
            px.extend_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
    px
}

/// 리더가 세는 숫자(8에서 2까지, 그 뒤로는 2)와 이번 초에서 지난 몫(0–1).
pub(crate) fn leader_count(rate: FrameRate, frame: i64) -> (i64, f64) {
    let seconds = frame as f64 * f64::from(rate.den()) / f64::from(rate.num());
    ((8 - seconds.floor() as i64).clamp(2, 8), seconds.fract())
}

/// 범용 카운트다운 리더의 프레임 `frame`(FilmCraft와 같다): 위에서 시계 방향으로 도는 어두운 바늘 자리, 두 고리와
/// 십자선, 고리 밖은 어둡게, 가운데에 세는 숫자(높이의 1/3).
pub(crate) fn leader((w, h): (u32, u32), rate: FrameRate, frame: i64) -> Vec<u8> {
    let (n, part) = leader_count(rate, frame);
    let (w, h) = (w.max(1) as usize, h.max(1) as usize);
    let sweep = part * TAU;
    let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
    let outer = h as f64 * 0.42;
    let grey = |v: f64| {
        let v = (v * 255.0) as u8;
        [v, v, v, 255]
    };
    let mut px = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = (x as f64 - cx, y as f64 - cy);
            let d = dx.hypot(dy);
            let angle = (dx.atan2(-dy) + TAU) % TAU;
            let ring = |r: f64, width: f64| (d - r).abs() < width;
            let c = if d > outer + 3.0 {
                0.2
            } else if ring(outer, 3.0) || ring(outer * 0.86, 2.0) || dx.abs() < 1.5 || dy.abs() < 1.5 {
                0.1
            } else if angle < sweep {
                0.55
            } else {
                0.78
            };
            px.extend_from_slice(&grey(c));
        }
    }
    draw_digit(&mut px, (w, h), n);
    px
}

/// 숫자 `n`을 그림 가운데에 거의 검은색으로 그린다(글자의 잉크 높이가 그림 높이의 1/3).
fn draw_digit(px: &mut [u8], (w, h): (usize, usize), n: i64) {
    // Inter의 숫자 높이는 글자 크기의 약 0.727이다.
    let size = h as f32 / 3.0 / 0.727;
    let content = draw::Content::Text {
        text: n.to_string(),
        style: TextStyle {
            size: size.max(1.0),
            ..TextStyle::default()
        },
        para: Default::default(),
        runs: Vec::new(),
    };
    let [x0, y0, x1, y1] = draw::bounds(&content);
    let (cw, ch) = ((x1 - x0).ceil() as usize + 4, (y1 - y0).ceil() as usize + 4);
    let mut canvas = Canvas::new(cw.max(1), ch.max(1));
    draw::draw(
        &mut canvas,
        &LayerSpec {
            content,
            look: Look {
                fill: Some([20.0 / 255.0, 20.0 / 255.0, 20.0 / 255.0, 1.0]),
                ..Look::default()
            },
            transform: Affine::translate(2.0 - x0, 2.0 - y0),
            opacity: 1.0,
        },
    );
    let digit = canvas.rgba8();
    // 잉크가 있는 곳의 가운데를 그림 가운데에 맞춘다.
    let (mut ix0, mut iy0, mut ix1, mut iy1) = (cw, ch, 0, 0);
    for y in 0..ch {
        for x in 0..cw {
            if digit[(y * cw + x) * 4 + 3] > 0 {
                (ix0, iy0, ix1, iy1) = (ix0.min(x), iy0.min(y), ix1.max(x + 1), iy1.max(y + 1));
            }
        }
    }
    if ix1 <= ix0 || iy1 <= iy0 {
        return;
    }
    let left = (w as i64 - (ix1 - ix0) as i64) / 2 - ix0 as i64;
    let top = (h as i64 - (iy1 - iy0) as i64) / 2 - iy0 as i64;
    for y in iy0..iy1 {
        for x in ix0..ix1 {
            let (tx, ty) = (x as i64 + left, y as i64 + top);
            if tx < 0 || ty < 0 || tx >= w as i64 || ty >= h as i64 {
                continue;
            }
            let src = &digit[(y * cw + x) * 4..(y * cw + x) * 4 + 4];
            let a = u32::from(src[3]);
            let at = (ty as usize * w + tx as usize) * 4;
            for k in 0..3 {
                let mixed = (u32::from(src[k]) * a + u32::from(px[at + k]) * (255 - a) + 127) / 255;
                px[at + k] = mixed as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(px: &[u8], w: u32, (x, y): (u32, u32)) -> [u8; 3] {
        let i = ((y * w + x) * 4) as usize;
        [px[i], px[i + 1], px[i + 2]]
    }

    #[test]
    fn bars_have_the_hd_layout() {
        // 1920×1080: 옆 칸 240, 바 너비 205.7, 윗줄은 630까지.
        let px = bars((1920, 1080));
        assert_eq!(at(&px, 1920, (100, 100)), [104, 104, 104]);
        assert_eq!(at(&px, 1920, (300, 100)), [191, 191, 191]);
        assert_eq!(at(&px, 1920, (500, 100)), [191, 191, 0]);
        assert_eq!(at(&px, 1920, (1600, 100)), [0, 0, 191]);
        assert_eq!(at(&px, 1920, (100, 650)), [0, 255, 255]);
        assert_eq!(at(&px, 1920, (300, 650)), [235, 235, 235]);
        assert_eq!(at(&px, 1920, (100, 750)), [255, 255, 0]);
        assert_eq!(at(&px, 1920, (1900, 750)), [255, 0, 0]);
        assert_eq!(at(&px, 1920, (800, 1000)), [255, 255, 255]);
        assert_eq!(at(&px, 1920, (1000, 1000)), [0, 0, 0]);
        // 아주 작아도 그린다.
        assert_eq!(bars((1, 1)).len(), 4);
    }

    #[test]
    fn the_leader_counts_down_from_eight_with_a_sweep_and_a_digit() {
        let rate = FrameRate::new(24, 1).unwrap();
        assert_eq!(leader_count(rate, 0), (8, 0.0));
        assert_eq!(leader_count(rate, 36), (7, 0.5));
        assert_eq!(leader_count(rate, 6 * 24), (2, 0.0));
        assert_eq!(leader_count(rate, 9 * 24).0, 2);
        let (w, h) = (320, 180);
        // 반 초: 오른쪽 위(바늘이 지나감)는 어둡고 왼쪽 위는 밝다. 고리 밖은 어둡다.
        let px = leader((w, h), rate, 12);
        assert_eq!(at(&px, w, (190, 40)), [140, 140, 140]);
        assert_eq!(at(&px, w, (130, 40)), [198, 198, 198]);
        assert_eq!(at(&px, w, (5, 5)), [51, 51, 51]);
        // 가운데에 숫자: 높이의 1/3쯤 되는 어두운 잉크가 있다(안쪽 고리 안에서, 십자선은 빼고 센다).
        let dark_rows = (30..150)
            .filter(|&y| !(88..=92).contains(&y))
            .filter(|&y| (130..190).any(|x| !(158..=162).contains(&x) && at(&px, w, (x, y))[0] < 60))
            .count();
        assert!((45..=65).contains(&dark_rows), "{dark_rows}");
        assert_ne!(leader((w, h), rate, 0), leader((w, h), rate, 24), "the digit changes");
    }
}
