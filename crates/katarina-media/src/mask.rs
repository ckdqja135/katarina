//! 마스크 그리기(FilmCraft `crates/render/src/mask.rs`): 마스크를 다각형으로 펴서 픽셀마다 덮임(0–1)을 구하고,
//! 알파에 덮임을 담은 그림(QOI)으로 작업 폴더에 둔다. 렌더 계획은 그 그림으로 층을 오려 낸다.
//!
//! 픽셀 가운데에서 다각형까지의 부호 거리 `sd`(안이 양수, 감김 수가 0이 아니면 안)로
//!
//! ```text
//! s = sd + 확장
//! w = max(페더, 1)
//! u = clamp(s / w + 0.5, 0, 1)
//! c = u + (smoothstep(u) − u)·min(페더, 1)        smoothstep(u) = u²(3 − 2u)
//! m = 불투명도 · (반전 ? 1 − c : c)
//! ```
//!
//! 페더 0은 가장자리를 가로지르는 1픽셀 선형 경사라 곧은 변에서는 정확한 상자 필터 덮임이다. 페더는 흐림이 아니라
//! 거리에 따른 감쇠로, (확장한) 가장자리를 가운데로 안팎에 반씩 걸친다. 확장은 거리를 옮겨 모양을 법선 방향으로
//! 키우거나 줄인다(키운 모서리는 둥글어진다). 마스크들은 위에서 아래로 모드대로 합친다.

use std::hash::{Hash, Hasher};
use std::io;
use std::ops::Range;

use katarina_core::mask::{Mask, MaskMode, MaskParam};
use katarina_core::{FrameRate, Tick, Timing};

/// 펴는 허용 오차(그림 픽셀): 현이 곡선에서 이보다 멀어지지 않는다.
pub const FLATTEN_TOLERANCE: f64 = 0.05;
/// 마스크 그림 파일 이름의 앞.
pub const PREFIX: &str = "mask-";
/// 그리는 방법이 바뀌면 올린다(파일 이름에 들어간다).
const VERSION: u32 = 1;

/// 마스크를 그릴 그림: 크기와 클립 픽셀 → 그림 픽셀(`px = clip · scale + offset`). 페더와 확장은 `scale.0`배.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Raster {
    pub size: (u32, u32),
    pub scale: (f64, f64),
    pub offset: (f64, f64),
}

/// 그릴 준비가 된 마스크 하나(그림 픽셀).
#[derive(Clone, Debug, PartialEq)]
pub struct FlatMask {
    /// 닫힌 다각형(마지막 점은 첫 점과 이어진다).
    pub pts: Vec<[f32; 2]>,
    pub feather: f32,
    pub expansion: f32,
    /// 0–1.
    pub opacity: f32,
    pub inverted: bool,
    pub mode: MaskMode,
}

/// 원본 시각 `at`의 활성 마스크(모드가 없음이 아닌 것)를 그림 픽셀의 다각형으로 편다.
pub fn prepare(masks: &[Mask], at: Tick, raster: &Raster) -> Vec<FlatMask> {
    let ((sx, sy), (ox, oy)) = (raster.scale, raster.offset);
    let tolerance = FLATTEN_TOLERANCE / sx.abs().max(sy.abs()).max(1e-6);
    masks
        .iter()
        .filter(|m| m.mode != MaskMode::None)
        .map(|m| FlatMask {
            pts: m
                .path_at(at)
                .flatten(tolerance)
                .into_iter()
                .map(|(x, y)| [(x * sx + ox) as f32, (y * sy + oy) as f32])
                .collect(),
            feather: (m.value_at(MaskParam::Feather, at).max(0.0) / 10.0 * sx) as f32,
            expansion: (m.value_at(MaskParam::Expansion, at) / 10.0 * sx) as f32,
            opacity: (m.value_at(MaskParam::Opacity, at) / 1000.0).clamp(0.0, 1.0) as f32,
            inverted: m.inverted,
            mode: m.mode,
        })
        .collect()
}

/// 부호 거리(확장을 더한 것)의 페더 감쇠.
#[inline]
pub fn falloff(s: f32, feather: f32) -> f32 {
    let w = feather.max(1.0);
    let u = (s / w + 0.5).clamp(0.0, 1.0);
    let smooth = u * u * (3.0 - 2.0 * u);
    u + (smooth - u) * feather.min(1.0)
}

/// 이보다 먼 거리는 덮임이 0이나 1로 찬다.
fn band(m: &FlatMask) -> f32 {
    m.expansion.abs() + m.feather.max(1.0) * 0.5 + 1.0
}

#[inline]
fn seg_dist2(px: f32, py: f32, a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let (qx, qy) = (px - a[0], py - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 {
        ((qx * dx + qy * dy) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (ex, ey) = (qx - dx * t, qy - dy * t);
    ex * ex + ey * ey
}

/// 마스크 하나의 `y`줄 덮임(`out`은 너비만큼): 감김 수는 그 줄과 변이 만나는 자리를 정렬해 세고, 거리는 줄에서
/// 띠 안에 있는 변만 잰다.
fn mask_row(m: &FlatMask, y: usize, out: &mut [f32]) {
    let n = m.pts.len();
    let py = y as f32 + 0.5;
    let b = band(m);
    let value = |sd: f32| {
        let c = falloff(sd + m.expansion, m.feather);
        m.opacity * if m.inverted { 1.0 - c } else { c }
    };
    if n < 3 {
        out.fill(value(-b));
        return;
    }
    // 줄과 변이 만나는 자리(x, 방향).
    let mut cross: Vec<(f32, i32)> = Vec::new();
    // 이 줄의 띠 안에 있는 변(a, b, 가장 작은 x, 가장 큰 x).
    let mut near: Vec<([f32; 2], [f32; 2], f32, f32)> = Vec::new();
    for i in 0..n {
        let (a, c) = (m.pts[i], m.pts[(i + 1) % n]);
        if (a[1] <= py) != (c[1] <= py) {
            let t = (py - a[1]) / (c[1] - a[1]);
            cross.push((a[0] + (c[0] - a[0]) * t, if c[1] > a[1] { 1 } else { -1 }));
        }
        if py >= a[1].min(c[1]) - b && py <= a[1].max(c[1]) + b {
            near.push((a, c, a[0].min(c[0]) - b, a[0].max(c[0]) + b));
        }
    }
    cross.sort_by(|p, q| p.0.total_cmp(&q.0));
    let (mut ci, mut wind) = (0, 0);
    for (x, o) in out.iter_mut().enumerate() {
        let px = x as f32 + 0.5;
        while ci < cross.len() && cross[ci].0 < px {
            wind += cross[ci].1;
            ci += 1;
        }
        let mut d2 = b * b;
        for (a, c, x0, x1) in &near {
            if px >= *x0 && px <= *x1 {
                d2 = d2.min(seg_dist2(px, py, *a, *c));
            }
        }
        let d = d2.sqrt();
        *o = value(if wind != 0 { d } else { -d });
    }
}

/// `w`×`h` 그림에서 마스크들을 합친 덮임. 활성 마스크가 없으면 `None`(효과가 어디에나 적용된다). 줄을 여러
/// 스레드로 나눠 그린다.
pub fn coverage(masks: &[FlatMask], w: usize, h: usize) -> Option<Vec<f32>> {
    let start = masks.iter().find(|m| m.mode != MaskMode::None)?.mode.start();
    let mut acc = vec![start; w * h];
    if w == 0 || h == 0 {
        return Some(acc);
    }
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(h);
    std::thread::scope(|scope| {
        for (part, rows) in acc.chunks_mut(w * h.div_ceil(threads)).enumerate() {
            let first = part * h.div_ceil(threads);
            scope.spawn(move || {
                let mut tmp = vec![0.0f32; w];
                for (i, row) in rows.chunks_mut(w).enumerate() {
                    for m in masks.iter().filter(|m| m.mode != MaskMode::None) {
                        mask_row(m, first + i, &mut tmp);
                        for (a, v) in row.iter_mut().zip(&tmp) {
                            *a = m.mode.combine(*a, *v).clamp(0.0, 1.0);
                        }
                    }
                }
            });
        }
    });
    Some(acc)
}

/// 원본 시각 `at`의 마스크 그림(RGBA8): 색은 흰색, 알파는 덮임(활성 마스크가 없으면 불투명).
pub fn rgba(masks: &[Mask], at: Tick, raster: &Raster) -> Vec<u8> {
    let (w, h) = (raster.size.0 as usize, raster.size.1 as usize);
    let cover = coverage(&prepare(masks, at, raster), w, h).unwrap_or_else(|| vec![1.0; w * h]);
    cover
        .iter()
        .flat_map(|c| [255, 255, 255, (c * 255.0).round() as u8])
        .collect()
}

/// 파일 이름의 해시: 마스크들, 그림, 판, 그리고 움직이는 마스크면 프레임 번호 → 원본 시각.
fn hash(masks: &[Mask], raster: &Raster, frames: Option<(FrameRate, Option<Timing>)>) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (VERSION, masks, raster.size).hash(&mut h);
    [raster.scale.0, raster.scale.1, raster.offset.0, raster.offset.1]
        .map(f64::to_bits)
        .hash(&mut h);
    frames
        .map(|(rate, timing)| (rate, timing.map(|t| (t.source_in, t.frames, t.pace))))
        .hash(&mut h);
    h.finish()
}

/// 정지 마스크(키프레임이 없는 것)의 그림 파일 이름.
pub fn file_name(masks: &[Mask], raster: &Raster) -> String {
    format!("{PREFIX}{:016x}.qoi", hash(masks, raster, None))
}

/// 움직이는 마스크의 프레임 `frame` 그림 파일 이름. 프레임은 구간이 세는 자리다: 원본을 1:1로 읽으면 원본
/// 프레임(시퀀스 프레임 레이트 `rate`), 아니면 클립 시간(`timing`).
pub fn frame_name(masks: &[Mask], raster: &Raster, rate: FrameRate, timing: Option<Timing>, frame: i64) -> String {
    format!(
        "{PREFIX}{:016x}-{frame:06}.qoi",
        hash(masks, raster, Some((rate, timing)))
    )
}

/// 프레임 그림 파일들의 이름 틀(FFmpeg의 이미지 순서 입력).
pub fn frame_pattern(masks: &[Mask], raster: &Raster, rate: FrameRate, timing: Option<Timing>) -> String {
    format!("{PREFIX}{:016x}-%06d.qoi", hash(masks, raster, Some((rate, timing))))
}

/// 정지 마스크의 그림을 LUT 폴더에 쓰고(이미 있으면 그대로) 그 이름을 돌려준다.
pub fn write_still(masks: &[Mask], raster: &Raster) -> io::Result<String> {
    let name = file_name(masks, raster);
    crate::hdr::write_lut(&name, || {
        crate::graphic::qoi(raster.size.0, raster.size.1, &rgba(masks, Tick(0), raster))
    })?;
    Ok(name)
}

/// 움직이는 마스크의 프레임 `frames`(이름은 [`frame_name`]과 같다)를 LUT 폴더에 쓴다. 이미 있는 것은 건너뛴다.
/// 미리 보기는 처음 읽는 것만 그린다([`crate::drawn`]).
pub fn write_frames(
    masks: &[Mask],
    raster: &Raster,
    rate: FrameRate,
    timing: Option<Timing>,
    frames: Range<i64>,
) -> io::Result<()> {
    let (masks, raster, first) = (masks.to_vec(), *raster, frames.start);
    crate::drawn::sequence(frames.end - first, false, move |k| {
        let frame = first + k;
        let at = timing.map_or_else(|| rate.frame_to_tick(frame), |t| t.source_at(frame, rate));
        crate::hdr::write_lut(&frame_name(&masks, &raster, rate, timing, frame), || {
            crate::graphic::qoi(raster.size.0, raster.size.1, &rgba(&masks, at, &raster))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use katarina_core::mask::MaskPath;

    fn mask(path: MaskPath, feather: f64) -> Mask {
        let mut m = Mask::new(1, "마스크 (1)", path);
        m.feather = (feather * 10.0) as i32;
        m
    }

    fn raster(w: u32, h: u32, scale: f64) -> Raster {
        Raster {
            size: (w, h),
            scale: (scale, scale),
            offset: (0.0, 0.0),
        }
    }

    fn cover(masks: &[Mask], scale: f64, w: u32, h: u32) -> Vec<f32> {
        coverage(&prepare(masks, Tick(0), &raster(w, h, scale)), w as usize, h as usize).unwrap()
    }

    /// 픽셀 하나의 덮임을 모든 변으로 바로 구한 것(줄 알고리즘이 따르는 정의).
    fn coverage_at(masks: &[FlatMask], x: f32, y: f32) -> Option<f32> {
        let mut acc = masks.iter().find(|m| m.mode != MaskMode::None)?.mode.start();
        for m in masks.iter().filter(|m| m.mode != MaskMode::None) {
            let n = m.pts.len();
            let mut wind = 0;
            let mut d2 = f32::INFINITY;
            for i in 0..n {
                let (a, c) = (m.pts[i], m.pts[(i + 1) % n]);
                if (a[1] <= y) != (c[1] <= y) {
                    let t = (y - a[1]) / (c[1] - a[1]);
                    if a[0] + (c[0] - a[0]) * t < x {
                        wind += if c[1] > a[1] { 1 } else { -1 };
                    }
                }
                d2 = d2.min(seg_dist2(x, y, a, c));
            }
            let d = if n < 3 { band(m) } else { d2.sqrt().min(band(m)) };
            let sd = if wind != 0 && n >= 3 { d } else { -d };
            let c = falloff(sd + m.expansion, m.feather);
            acc = m
                .mode
                .combine(acc, m.opacity * if m.inverted { 1.0 - c } else { c })
                .clamp(0.0, 1.0);
        }
        Some(acc)
    }

    #[test]
    fn hard_rect_is_exact_box_coverage() {
        // 픽셀 경계의 변은 안 1, 밖 0. 반 픽셀에 걸친 변은 0.5.
        let c = cover(&[mask(MaskPath::rect(2.0, 2.0, 6.5, 6.0), 0.0)], 1.0, 10, 10);
        assert_eq!(c[3 * 10 + 3], 1.0);
        assert_eq!(c[3 * 10 + 1], 0.0);
        assert!((c[3 * 10 + 6] - 0.5).abs() < 1e-6, "{}", c[3 * 10 + 6]);
        assert_eq!(c[8 * 10 + 3], 0.0);
    }

    #[test]
    fn ellipse_area_matches_analytic() {
        let (rx, ry) = (37.3, 21.7);
        let c = cover(&[mask(MaskPath::ellipse((50.2, 40.1), (rx, ry)), 0.0)], 1.0, 100, 80);
        let area: f64 = c.iter().map(|v| f64::from(*v)).sum();
        let exact = std::f64::consts::PI * rx * ry;
        assert!((area - exact).abs() / exact < 0.002, "{area} vs {exact}");
    }

    #[test]
    fn feather_is_a_symmetric_distance_falloff() {
        let c = cover(&[mask(MaskPath::rect(20.0, -100.0, 200.0, 200.0), 10.0)], 1.0, 60, 4);
        // x = 20의 변: 그 자리는 0.5, 5픽셀 떨어지면 찬다, 대칭이다.
        assert!((c[19] + c[20] - 1.0).abs() < 1e-5, "{} {}", c[19], c[20]);
        assert!(c[13] < 1e-6 && c[26] > 1.0 - 1e-6, "{} {}", c[13], c[26]);
        assert!((14..26).all(|x| c[x + 1] >= c[x]), "monotonic");
    }

    #[test]
    fn expansion_inverted_opacity_modes() {
        let mut m = mask(MaskPath::rect(10.0, 10.0, 20.0, 20.0), 0.0);
        m.expansion = 50;
        let c = cover(std::slice::from_ref(&m), 1.0, 30, 30);
        assert_eq!((c[15 * 30 + 6], c[15 * 30 + 4]), (1.0, 0.0), "expanded by 5");
        m.inverted = true;
        m.opacity = 500;
        let c = cover(std::slice::from_ref(&m), 1.0, 30, 30);
        assert_eq!((c[15 * 30 + 15], c[2]), (0.0, 0.5));
        // 큰 사각형에서 구멍을 뺀다. 빼기 하나만 있으면 화면 전체에서 뺀다.
        let big = mask(MaskPath::rect(0.0, 0.0, 30.0, 30.0), 0.0);
        let mut hole = mask(MaskPath::rect(10.0, 10.0, 20.0, 20.0), 0.0);
        hole.mode = MaskMode::Subtract;
        let c = cover(&[big, hole.clone()], 1.0, 30, 30);
        assert_eq!((c[15 * 30 + 15], c[5 * 30 + 5]), (0.0, 1.0));
        let c = cover(&[hole], 1.0, 40, 40);
        assert_eq!((c[15 * 40 + 15], c[35 * 40 + 35]), (0.0, 1.0));
        // 없음뿐이면 활성 마스크가 없다.
        let mut off = mask(MaskPath::rect(0.0, 0.0, 5.0, 5.0), 0.0);
        off.mode = MaskMode::None;
        assert_eq!(coverage(&prepare(&[off], Tick(0), &raster(8, 8, 1.0)), 8, 8), None);
    }

    #[test]
    fn row_algorithm_matches_brute_force() {
        let mut a = mask(MaskPath::ellipse((30.0, 25.0), (20.0, 12.0)), 6.0);
        a.expansion = -20;
        let mut b = mask(MaskPath::polygon(&[(5.0, 5.0), (50.0, 10.0), (20.0, 45.0)]), 0.0);
        b.mode = MaskMode::Difference;
        b.inverted = true;
        let (w, h) = (48, 40);
        let flat = prepare(&[a, b], Tick(0), &raster(w, h, 0.8));
        let c = coverage(&flat, w as usize, h as usize).unwrap();
        for y in 0..h as usize {
            for x in 0..w as usize {
                let r = coverage_at(&flat, x as f32 + 0.5, y as f32 + 0.5).unwrap();
                assert!(
                    (r - c[y * w as usize + x]).abs() < 1e-5,
                    "({x},{y}) {r} vs {}",
                    c[y * w as usize + x]
                );
            }
        }
    }

    #[test]
    fn the_raster_places_clip_pixels_and_scales_feather() {
        // 클립 (10, 10)–(20, 20)을 2배로 (5, 3)만큼 옮겨 그리면 (25, 23)–(45, 43).
        let r = Raster {
            size: (60, 60),
            scale: (2.0, 2.0),
            offset: (5.0, 3.0),
        };
        let flat = prepare(&[mask(MaskPath::rect(10.0, 10.0, 20.0, 20.0), 3.0)], Tick(0), &r);
        assert_eq!(flat[0].pts[0], [25.0, 23.0]);
        assert_eq!(flat[0].pts[2], [45.0, 43.0]);
        assert_eq!(flat[0].feather, 6.0);
    }

    /// LUT 폴더에서 FFmpeg로 그림 파일들을 RGBA로 읽는다.
    fn decode(input: &[&str], frames: usize, size: (u32, u32)) -> Vec<Vec<u8>> {
        let tools = katarina_testkit::tools();
        let raw = katarina_testkit::run(
            std::process::Command::new(&tools.ffmpeg)
                .current_dir(crate::hdr::lut_dir())
                .args(["-hide_banner", "-loglevel", "error"])
                .args(input)
                .args([
                    "-frames:v",
                    &frames.to_string(),
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "rgba",
                    "pipe:1",
                ]),
        );
        raw.chunks((size.0 * size.1 * 4) as usize).map(<[u8]>::to_vec).collect()
    }

    #[test]
    fn still_and_animated_masks_are_qoi_files_ffmpeg_reads() {
        let r = raster(64, 48, 1.0);
        let mut m = mask(MaskPath::ellipse((32.0, 24.0), (20.0, 15.0)), 4.0);
        let still = write_still(std::slice::from_ref(&m), &r).unwrap();
        assert!(still.starts_with(PREFIX) && still.ends_with(".qoi"));
        let pixels = &decode(&["-i", &still], 1, r.size)[0];
        let expected = rgba(std::slice::from_ref(&m), Tick(0), &r);
        assert_eq!(pixels, &expected);
        assert_eq!((pixels[3], pixels[(24 * 64 + 32) * 4 + 3]), (0, 255));
        // 불투명도가 1초 동안 100 %에서 0으로: 프레임 10–12(30fps)는 차례로 흐려진다.
        let rate = FrameRate::new(30, 1).unwrap();
        m.opacity_keys = vec![
            katarina_core::Keyframe::new(Tick(0), (1000, 0)),
            katarina_core::Keyframe::new(rate.frame_to_tick(30), (0, 0)),
        ];
        let moving = [m];
        write_frames(&moving, &r, rate, None, 10..13).unwrap();
        let pattern = frame_pattern(&moving, &r, rate, None);
        let frames = decode(&["-start_number", "10", "-i", &pattern], 3, r.size);
        for (f, pixels) in (10..13).zip(&frames) {
            assert_eq!(pixels, &rgba(&moving, rate.frame_to_tick(f), &r), "frame {f}");
        }
        let centre: Vec<u8> = frames.iter().map(|f| f[(24 * 64 + 32) * 4 + 3]).collect();
        assert!(centre[0] == 170 && centre[1] < 170 && centre[2] == 153, "{centre:?}");
        // 다른 시간(속도를 바꾼 클립)이면 다른 파일이다.
        let timing = Timing {
            source_in: Tick(0),
            frames: 30,
            pace: katarina_core::Pace {
                speed: 5000,
                ..katarina_core::Pace::default()
            },
            interpolation: katarina_core::TimeInterpolation::FrameSampling,
        };
        assert_ne!(
            frame_name(&moving, &r, rate, None, 10),
            frame_name(&moving, &r, rate, Some(timing), 10)
        );
        for name in std::iter::once(still).chain((10..13).map(|f| frame_name(&moving, &r, rate, None, f))) {
            std::fs::remove_file(crate::hdr::lut_dir().join(name)).unwrap();
        }
    }
}
