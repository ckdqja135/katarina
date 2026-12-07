//! 경로를 덮임(coverage) 마스크로 그리기: 변환 행렬, 곡선 펴기, 0이 아닌 감김 규칙 채우기(픽셀 한 줄을 다섯
//! 줄로 나눠 가로는 정확한 넓이), 윤곽선 굵게 하기, 도형 경로(둥근 사각형, 타원, 다각형). FilmCraft
//! (`crates/text/src/raster.rs`)와 같은 방식이다.

/// 2차원 아핀 변환 `[a, b, c, d, e, f]`: `(x, y) → (a·x + c·y + e, b·x + d·y + f)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine(pub [f32; 6]);

impl Affine {
    pub const IDENTITY: Affine = Affine([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    pub fn translate(x: f32, y: f32) -> Affine {
        Affine([1.0, 0.0, 0.0, 1.0, x, y])
    }

    pub fn scale(x: f32, y: f32) -> Affine {
        Affine([x, 0.0, 0.0, y, 0.0, 0.0])
    }

    /// 화면에서 시계 방향 회전(도, y가 아래).
    pub fn rotate(degrees: f32) -> Affine {
        let (s, c) = degrees.to_radians().sin_cos();
        Affine([c, s, -s, c, 0.0, 0.0])
    }

    pub fn apply(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }

    /// 이동을 뺀 변환(벡터에).
    pub fn apply_vector(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let [a, b, c, d, ..] = self.0;
        (a * x + c * y, b * x + d * y)
    }

    /// `self · other`: `other`를 먼저 적용한다.
    pub fn then_after(&self, other: &Affine) -> Affine {
        let [a, b, c, d, e, f] = self.0;
        let [a2, b2, c2, d2, e2, f2] = other.0;
        Affine([
            a * a2 + c * b2,
            b * a2 + d * b2,
            a * c2 + c * d2,
            b * c2 + d * d2,
            a * e2 + c * f2 + e,
            b * e2 + d * f2 + f,
        ])
    }

    /// 넓이 배율의 제곱근.
    pub fn scale_factor(&self) -> f32 {
        let [a, b, c, d, ..] = self.0;
        (a * d - b * c).abs().sqrt()
    }

    pub fn inverse(&self) -> Option<Affine> {
        let [a, b, c, d, e, f] = self.0;
        let det = a * d - b * c;
        if det.abs() < 1e-8 || !det.is_finite() {
            return None;
        }
        let (ia, ib, ic, id) = (d / det, -b / det, -c / det, a / det);
        Some(Affine([ia, ib, ic, id, -(ia * e + ic * f), -(ib * e + id * f)]))
    }
}

/// 닫힌 꺾은선들(장치 좌표).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    pub contours: Vec<Vec<(f32, f32)>>,
}

/// 곡선을 펴며 경로를 만든다. 점은 `transform`을 거쳐 장치 좌표가 된다.
pub struct PathBuilder {
    transform: Affine,
    path: Path,
    current: Vec<(f32, f32)>,
    last: (f32, f32),
}

impl PathBuilder {
    pub fn new(transform: Affine) -> Self {
        Self {
            transform,
            path: Path::default(),
            current: Vec::new(),
            last: (0.0, 0.0),
        }
    }

    fn flush(&mut self) {
        if self.current.len() >= 2 {
            self.path.contours.push(std::mem::take(&mut self.current));
        } else {
            self.current.clear();
        }
    }

    pub fn move_to(&mut self, x: f32, y: f32) {
        self.flush();
        let p = self.transform.apply((x, y));
        self.current.push(p);
        self.last = p;
    }

    pub fn line_to(&mut self, x: f32, y: f32) {
        let p = self.transform.apply((x, y));
        if self.current.is_empty() {
            self.current.push(self.last);
        }
        self.current.push(p);
        self.last = p;
    }

    pub fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (p0, c, p) = (self.last, self.transform.apply((cx, cy)), self.transform.apply((x, y)));
        let dd = ((p0.0 - 2.0 * c.0 + p.0).abs() + (p0.1 - 2.0 * c.1 + p.1).abs()).max(0.01);
        let n = ((2.0 * dd).sqrt().ceil() as usize).clamp(1, 64);
        if self.current.is_empty() {
            self.current.push(p0);
        }
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            self.current.push((
                u * u * p0.0 + 2.0 * u * t * c.0 + t * t * p.0,
                u * u * p0.1 + 2.0 * u * t * c.1 + t * t * p.1,
            ));
        }
        self.last = p;
    }

    pub fn curve_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) {
        let p0 = self.last;
        let (c1, c2, p) = (
            self.transform.apply((c1x, c1y)),
            self.transform.apply((c2x, c2y)),
            self.transform.apply((x, y)),
        );
        let dd = ((p0.0 - 2.0 * c1.0 + c2.0).abs()
            + (p0.1 - 2.0 * c1.1 + c2.1).abs()
            + (c1.0 - 2.0 * c2.0 + p.0).abs()
            + (c1.1 - 2.0 * c2.1 + p.1).abs())
        .max(0.01);
        let n = ((3.0 * dd).sqrt().ceil() as usize).clamp(1, 96);
        if self.current.is_empty() {
            self.current.push(p0);
        }
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.current.push((
                a * p0.0 + b * c1.0 + c * c2.0 + d * p.0,
                a * p0.1 + b * c1.1 + c * c2.1 + d * p.1,
            ));
        }
        self.last = p;
    }

    pub fn close(&mut self) {
        self.flush();
    }

    pub fn finish(mut self) -> Path {
        self.flush();
        self.path
    }
}

impl skrifa::outline::OutlinePen for PathBuilder {
    fn move_to(&mut self, x: f32, y: f32) {
        PathBuilder::move_to(self, x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        PathBuilder::line_to(self, x, y);
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        PathBuilder::quad_to(self, cx0, cy0, x, y);
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        PathBuilder::curve_to(self, cx0, cy0, cx1, cy1, x, y);
    }
    fn close(&mut self) {
        PathBuilder::close(self);
    }
}

/// 덮임 마스크(0–1). `x0, y0`은 캔버스에서의 왼쪽 위다.
#[derive(Clone, Debug, PartialEq)]
pub struct Mask {
    pub x0: i32,
    pub y0: i32,
    pub w: usize,
    pub h: usize,
    pub data: Vec<f32>,
}

impl Mask {
    pub fn new(x0: i32, y0: i32, w: usize, h: usize) -> Mask {
        Mask {
            x0,
            y0,
            w,
            h,
            data: vec![0.0; w * h],
        }
    }

    pub fn same_frame(&self) -> Mask {
        Mask::new(self.x0, self.y0, self.w, self.h)
    }

    /// 경로를 0이 아닌 감김 규칙으로 채워 더한다(1에서 멈춘다).
    pub fn fill(&mut self, path: &Path) {
        // 변: (y 위, y 아래, 위의 x, 기울기 dx/dy, 방향).
        let mut edges: Vec<(f32, f32, f32, f32, i32)> = Vec::new();
        for c in &path.contours {
            for i in 0..c.len() {
                let (a, b) = (c[i], c[(i + 1) % c.len()]);
                if !(a.0.is_finite() && a.1.is_finite() && b.0.is_finite() && b.1.is_finite()) || a.1 == b.1 {
                    continue;
                }
                let (top, bottom, dir) = if a.1 < b.1 { (a, b, 1) } else { (b, a, -1) };
                edges.push((
                    top.1 - self.y0 as f32,
                    bottom.1 - self.y0 as f32,
                    top.0 - self.x0 as f32,
                    (bottom.0 - top.0) / (bottom.1 - top.1),
                    dir,
                ));
            }
        }
        if edges.is_empty() {
            return;
        }
        edges.sort_by(|a, b| a.0.total_cmp(&b.0));
        let first = edges[0].0.floor().max(0.0) as usize;
        let last = edges
            .iter()
            .map(|e| e.1)
            .fold(f32::NEG_INFINITY, f32::max)
            .ceil()
            .min(self.h as f32);
        if last <= 0.0 {
            return;
        }
        let last = last as usize;
        let mut row = vec![0f32; self.w + 2];
        let mut active: Vec<usize> = Vec::new();
        let mut next = 0;
        let mut crossings: Vec<(f32, i32)> = Vec::new();
        const SUB: usize = 5;
        for y in first..last {
            let (y_top, y_bottom) = (y as f32, y as f32 + 1.0);
            while next < edges.len() && edges[next].0 < y_bottom {
                active.push(next);
                next += 1;
            }
            active.retain(|&i| edges[i].1 > y_top);
            if active.is_empty() {
                continue;
            }
            row.iter_mut().for_each(|v| *v = 0.0);
            let (mut lo, mut hi) = (usize::MAX, 0usize);
            for k in 0..SUB {
                let ys = y as f32 + (k as f32 + 0.5) / SUB as f32;
                crossings.clear();
                for &i in &active {
                    let (t, b, x, slope, dir) = edges[i];
                    if ys >= t && ys < b {
                        crossings.push((x + (ys - t) * slope, dir));
                    }
                }
                crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut winding = 0;
                let mut start = 0.0;
                for &(x, dir) in &crossings {
                    let before = winding;
                    winding += dir;
                    if before == 0 && winding != 0 {
                        start = x;
                    } else if before != 0 && winding == 0 {
                        span(&mut row, start, x, 1.0 / SUB as f32, self.w, &mut lo, &mut hi);
                    }
                }
            }
            if lo > hi {
                continue;
            }
            let out = &mut self.data[y * self.w..(y + 1) * self.w];
            for x in lo..=hi.min(self.w - 1) {
                out[x] = (out[x] + row[x]).min(1.0);
            }
        }
    }

    /// 캔버스 점 `(x, y)`의 값(밖은 0).
    pub fn at(&self, x: i32, y: i32) -> f32 {
        let (lx, ly) = (x - self.x0, y - self.y0);
        if lx < 0 || ly < 0 || lx as usize >= self.w || ly as usize >= self.h {
            return 0.0;
        }
        self.data[ly as usize * self.w + lx as usize]
    }
}

/// 한 줄의 `[x0, x1)` 구간에 넓이 `weight`만큼 더한다(양 끝은 걸친 만큼).
fn span(row: &mut [f32], x0: f32, x1: f32, weight: f32, w: usize, lo: &mut usize, hi: &mut usize) {
    let (x0, x1) = (x0.max(0.0), x1.min(w as f32));
    if x1 <= x0 {
        return;
    }
    let (i0, i1) = (x0.floor() as usize, (x1.ceil() as usize).saturating_sub(1));
    *lo = (*lo).min(i0);
    *hi = (*hi).max(i1);
    if i0 == i1 {
        row[i0] += (x1 - x0) * weight;
        return;
    }
    row[i0] += (i0 as f32 + 1.0 - x0) * weight;
    for v in &mut row[i0 + 1..i1] {
        *v += weight;
    }
    row[i1] += (x1 - i1 as f32) * weight;
}

/// 윤곽선을 바깥으로 `d`만큼 민다(가짜 굵게). 구멍은 줄어든다.
pub fn embolden(path: &mut Path, d: f32) {
    if d <= 0.0 {
        return;
    }
    let area: f32 = path
        .contours
        .iter()
        .map(|c| {
            (0..c.len())
                .map(|i| {
                    let (a, b) = (c[i], c[(i + 1) % c.len()]);
                    a.0 * b.1 - b.0 * a.1
                })
                .sum::<f32>()
        })
        .sum();
    let sign = if area >= 0.0 { 1.0 } else { -1.0 };
    for c in &mut path.contours {
        let n = c.len();
        if n < 3 {
            continue;
        }
        let normal = |a: (f32, f32), b: (f32, f32)| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len = dx.hypot(dy).max(1e-6);
            (sign * dy / len, -sign * dx / len)
        };
        let old = c.clone();
        for i in 0..n {
            let (prev, cur, next) = (old[(i + n - 1) % n], old[i], old[(i + 1) % n]);
            let (n1, n2) = (normal(prev, cur), normal(cur, next));
            let (mx, my) = (n1.0 + n2.0, n1.1 + n2.1);
            let len = mx.hypot(my);
            c[i] = if len < 1e-6 {
                (cur.0 + n1.0 * d, cur.1 + n1.1 * d)
            } else {
                let (mx, my) = (mx / len, my / len);
                let cos = (mx * n1.0 + my * n1.1).max(0.35);
                (cur.0 + mx * d / cos, cur.1 + my * d / cos)
            };
        }
    }
}

/// 둥근 사각형 `[x0, y0, x1, y1]`(반지름은 짧은 변의 절반까지).
pub fn round_rect(b: &mut PathBuilder, r: [f32; 4], radius: f32) {
    let [x0, y0, x1, y1] = r;
    let radius = radius.clamp(0.0, ((x1 - x0).min(y1 - y0) / 2.0).max(0.0));
    if radius <= 0.0 {
        b.move_to(x0, y0);
        b.line_to(x1, y0);
        b.line_to(x1, y1);
        b.line_to(x0, y1);
        b.close();
        return;
    }
    let k = 0.552_284_8 * radius;
    b.move_to(x0 + radius, y0);
    b.line_to(x1 - radius, y0);
    b.curve_to(x1 - radius + k, y0, x1, y0 + radius - k, x1, y0 + radius);
    b.line_to(x1, y1 - radius);
    b.curve_to(x1, y1 - radius + k, x1 - radius + k, y1, x1 - radius, y1);
    b.line_to(x0 + radius, y1);
    b.curve_to(x0 + radius - k, y1, x0, y1 - radius + k, x0, y1 - radius);
    b.line_to(x0, y0 + radius);
    b.curve_to(x0, y0 + radius - k, x0 + radius - k, y0, x0 + radius, y0);
    b.close();
}

/// 가운데가 `(cx, cy)`, 반지름 `rx, ry`인 타원.
pub fn ellipse(b: &mut PathBuilder, cx: f32, cy: f32, rx: f32, ry: f32) {
    let (kx, ky) = (0.552_284_8 * rx, 0.552_284_8 * ry);
    b.move_to(cx + rx, cy);
    b.curve_to(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry);
    b.curve_to(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy);
    b.curve_to(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry);
    b.curve_to(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy);
    b.close();
}

/// 꼭짓점 `n`개의 다각형(첫 꼭짓점이 위).
pub fn polygon(b: &mut PathBuilder, w: f32, h: f32, n: usize) {
    for i in 0..n {
        let a = std::f32::consts::TAU * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
        let (x, y) = (a.cos() * w / 2.0, a.sin() * h / 2.0);
        if i == 0 {
            b.move_to(x, y);
        } else {
            b.line_to(x, y);
        }
    }
    b.close();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_square_fills_exactly_and_edges_are_fractional() {
        let mut m = Mask::new(0, 0, 10, 10);
        let mut b = PathBuilder::new(Affine::IDENTITY);
        round_rect(&mut b, [2.0, 2.0, 6.5, 6.0], 0.0);
        m.fill(&b.finish());
        assert!((m.at(3, 3) - 1.0).abs() < 1e-5);
        assert!((m.at(6, 3) - 0.5).abs() < 1e-5, "{}", m.at(6, 3));
        assert_eq!(m.at(7, 3), 0.0);
        assert_eq!(m.at(3, 6), 0.0);
        let total: f32 = m.data.iter().sum();
        assert!((total - 4.5 * 4.0).abs() < 1e-3);
    }

    #[test]
    fn transforms_compose_and_invert() {
        let m = Affine::translate(10.0, 5.0)
            .then_after(&Affine::rotate(90.0))
            .then_after(&Affine::scale(2.0, 2.0));
        let p = m.apply((1.0, 0.0));
        assert!((p.0 - 10.0).abs() < 1e-4 && (p.1 - 7.0).abs() < 1e-4, "{p:?}");
        let back = m.inverse().unwrap().apply(p);
        assert!((back.0 - 1.0).abs() < 1e-4 && back.1.abs() < 1e-4);
        assert!((m.scale_factor() - 2.0).abs() < 1e-5);
    }
}
