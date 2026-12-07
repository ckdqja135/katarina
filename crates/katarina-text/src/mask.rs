//! 마스크 연산: 선(바깥·가운데·안쪽, 덮임 마스크의 유클리드 거리 변환으로), 상자 흐림 세 번(가우시안 근사),
//! 정수 픽셀 옮기기. FilmCraft(`crates/text/src/mask.rs`)와 같은 식이다.

use crate::raster::Mask;

/// 선의 종류.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StrokeKind {
    #[default]
    Outer,
    Center,
    Inner,
}

/// 1차원 제곱 거리 변환(Felzenszwalb–Huttenlocher). `f`는 칸마다의 비용(0이나 무한).
fn edt_1d(f: &[f32], out: &mut [f32], v: &mut Vec<usize>, z: &mut Vec<f32>) {
    let n = f.len();
    v.clear();
    z.clear();
    let mut k = 0usize;
    v.push(0);
    z.push(f32::NEG_INFINITY);
    z.push(f32::INFINITY);
    for q in 1..n {
        if f[q] == f32::INFINITY {
            continue;
        }
        if f[v[k]] == f32::INFINITY {
            v[k] = q;
            continue;
        }
        loop {
            let p = v[k];
            let s = ((f[q] + (q * q) as f32) - (f[p] + (p * p) as f32)) / (2.0 * (q as f32 - p as f32));
            if s <= z[k] && k > 0 {
                k -= 1;
                v.truncate(k + 1);
                z.truncate(k + 2);
                continue;
            }
            if s <= z[k] {
                v[k] = q;
                z[k + 1] = f32::INFINITY;
                break;
            }
            k += 1;
            v.push(q);
            z.truncate(k);
            z.push(s);
            z.push(f32::INFINITY);
            break;
        }
    }
    if f[v[0]] == f32::INFINITY {
        out.iter_mut().for_each(|o| *o = f32::INFINITY);
        return;
    }
    let mut k = 0;
    for (q, o) in out.iter_mut().enumerate() {
        while z[k + 1] < q as f32 {
            k += 1;
        }
        let p = v[k];
        let d = q as f32 - p as f32;
        *o = d * d + f[p];
    }
}

/// 2차원 거리(픽셀 가운데 사이): `seed`가 참인 가장 가까운 칸까지.
fn distance(w: usize, h: usize, seed: impl Fn(usize) -> bool) -> Vec<f32> {
    let mut grid: Vec<f32> = (0..w * h).map(|i| if seed(i) { 0.0 } else { f32::INFINITY }).collect();
    let (mut v, mut z) = (Vec::new(), Vec::new());
    let mut col = vec![0f32; h];
    let mut out = vec![0f32; h.max(w)];
    for x in 0..w {
        for y in 0..h {
            col[y] = grid[y * w + x];
        }
        edt_1d(&col, &mut out[..h], &mut v, &mut z);
        for y in 0..h {
            grid[y * w + x] = out[y];
        }
    }
    let mut row = vec![0f32; w];
    for y in 0..h {
        row.copy_from_slice(&grid[y * w..(y + 1) * w]);
        edt_1d(&row, &mut out[..w], &mut v, &mut z);
        for x in 0..w {
            grid[y * w + x] = out[x].sqrt();
        }
    }
    grid
}

/// 덮임 `c`의 선 마스크(너비 `width` 장치 px).
pub fn stroke(c: &Mask, width: f32, kind: StrokeKind) -> Mask {
    let mut out = c.same_frame();
    if width <= 0.0 || c.w == 0 || c.h == 0 {
        return out;
    }
    let outside = distance(c.w, c.h, |i| c.data[i] >= 0.5);
    let inside = distance(c.w, c.h, |i| c.data[i] < 0.5);
    for i in 0..c.data.len() {
        let cov = c.data[i];
        let sd = if cov > 0.0 && cov < 1.0 {
            0.5 - cov
        } else if cov >= 0.5 {
            -(inside[i] - 0.5).max(0.0)
        } else {
            (outside[i] - 0.5).max(0.0)
        };
        out.data[i] = match kind {
            StrokeKind::Outer => (width + 0.5 - sd).clamp(0.0, 1.0).max(cov),
            StrokeKind::Center => (width / 2.0 + 0.5 - sd.abs()).clamp(0.0, 1.0),
            StrokeKind::Inner => (width + 0.5 + sd).clamp(0.0, 1.0).min(cov),
        };
    }
    out
}

/// 표준 편차 `sigma`(장치 px)의 흐림: 상자 흐림을 가로·세로로 세 번(밖은 0).
pub fn blur(m: &mut Mask, sigma: f32) {
    if sigma < 0.3 || m.w == 0 || m.h == 0 {
        return;
    }
    let r = ((sigma * sigma + 1.0).sqrt().round() as usize).max(1);
    let (w, h) = (m.w, m.h);
    let mut line = Vec::new();
    let mut acc = Vec::new();
    let mut pass = |data: &mut [f32], n: usize, stride: usize, count: usize, step: usize| {
        for k in 0..count {
            line.clear();
            line.extend((0..n).map(|i| data[k * step + i * stride]));
            acc.clear();
            acc.push(0.0f32);
            for v in &line {
                acc.push(acc.last().unwrap() + v);
            }
            let norm = 1.0 / (2 * r + 1) as f32;
            for i in 0..n {
                let (a, b) = (i.saturating_sub(r), (i + r + 1).min(n));
                data[k * step + i * stride] = (acc[b] - acc[a]) * norm;
            }
        }
    };
    for _ in 0..3 {
        pass(&mut m.data, w, 1, h, w);
        pass(&mut m.data, h, w, w, 1);
    }
}

/// 마스크를 정수 픽셀 `(dx, dy)`만큼 옮긴다(밖으로 나간 것은 버린다).
pub fn shift(m: &Mask, dx: i32, dy: i32) -> Mask {
    let mut out = m.same_frame();
    for y in 0..m.h as i32 {
        let sy = y - dy;
        if sy < 0 || sy >= m.h as i32 {
            continue;
        }
        for x in 0..m.w as i32 {
            let sx = x - dx;
            if sx < 0 || sx >= m.w as i32 {
                continue;
            }
            out.data[y as usize * m.w + x as usize] = m.data[sy as usize * m.w + sx as usize];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_outer_stroke_of_four_covers_four_pixels() {
        let mut m = Mask::new(0, 0, 20, 20);
        for y in 8..12 {
            for x in 8..12 {
                m.data[y * 20 + x] = 1.0;
            }
        }
        let s = stroke(&m, 4.0, StrokeKind::Outer);
        assert_eq!(s.at(4, 10), 1.0, "4 px out");
        assert_eq!(s.at(3, 10), 0.0, "5 px out");
        assert_eq!(s.at(10, 10), 1.0, "keeps the inside");
        let inner = stroke(&m, 1.0, StrokeKind::Inner);
        assert_eq!(inner.at(8, 10), 1.0);
        assert_eq!(inner.at(9, 10), 0.0);
        let mut b = m.clone();
        blur(&mut b, 2.0);
        let total: f32 = b.data.iter().sum();
        assert!((total - 16.0).abs() < 0.5, "blur keeps the mass: {total}");
        assert_eq!(shift(&m, 3, 0).at(11 + 3, 10), 1.0);
    }
}
