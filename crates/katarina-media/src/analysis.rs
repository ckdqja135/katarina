//! 클립의 장들을 미리 읽어 분석하는 효과(워프 안정기, 자동 리프레임, 자동 정렬)의 분석(FilmCraft
//! `crates/render/src/track.rs`, `vfx/temporal.rs`, `vfx/distort.rs`의 식).
//!
//! 분석은 그 클립 자신의 그림(효과·모션 없이, 클립 시간의 시퀀스 프레임 격자, [`katarina_core::clip_frames`])을
//! FFmpeg로 작게 읽어 Rust로 한다. 그림을 그리기 전에 [`prepare`]가 계획의 분석하는 효과마다 결과를 메모리에
//! 둔다(같은 클립과 설정은 한 번만, 동시에 부르면 뒤의 쪽이 기다린다). 필터 그래프는 그 결과로 프레임마다의 사상을
//! 쓴다. 결과가 없으면 효과는 아무것도 하지 않는다(FilmCraft가 환경 없이 그릴 때처럼).
//!
//! - 안정기([`path`]): 이웃한 장 사이의 움직임. Shi–Tomasi 특징점, 피라미드 Lucas–Kanade(앞뒤로 따라가 0.5픽셀
//!   안에 돌아오는 것만), RANSAC 이동·유사 변환. 가로 480(상세 분석 960) 픽셀.
//! - 리프레임([`centroids`]): 장마다 기울기 에너지의 무게 중심(가로 160 픽셀 이하).
//! - 정렬([`boxes`]): 장마다 투명도가 0.01보다 큰 곳의 경계 상자(원본 크기). 투명도가 없는 원본은 읽지 않는다.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use katarina_core::grade::{linear_to_srgb, srgb_to_linear};
use katarina_core::{Clip, FxKind, OutputSettings, RenderPlan, clip_frames};

use crate::FfmpegTools;
use crate::decode::{read_frame, video_command};

/// 아핀 사상 `[a, b, c, d, e, f]`: x' = a·x + c·y + e, y' = b·x + d·y + f(FilmCraft `Affine`과 같은 배치).
pub(crate) type Affine = [f64; 6];

pub(crate) const IDENTITY: Affine = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `m`을 먼저 하고 `n`을 한다(n ∘ m, FilmCraft `n.then_apply(&m)`).
pub(crate) fn then(n: Affine, m: Affine) -> Affine {
    [
        n[0] * m[0] + n[2] * m[1],
        n[1] * m[0] + n[3] * m[1],
        n[0] * m[2] + n[2] * m[3],
        n[1] * m[2] + n[3] * m[3],
        n[0] * m[4] + n[2] * m[5] + n[4],
        n[1] * m[4] + n[3] * m[5] + n[5],
    ]
}

pub(crate) fn translate(x: f64, y: f64) -> Affine {
    [1.0, 0.0, 0.0, 1.0, x, y]
}

pub(crate) fn scale(s: f64) -> Affine {
    [s, 0.0, 0.0, s, 0.0, 0.0]
}

pub(crate) fn apply(m: &Affine, (x, y): (f64, f64)) -> (f64, f64) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

pub(crate) fn inverse(m: &Affine) -> Option<Affine> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let (a, b, c, d) = (m[3] * inv, -m[1] * inv, -m[2] * inv, m[0] * inv);
    Some([a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])])
}

// ------------------------------------------------------------------ 추적(FilmCraft `track.rs`)

/// 한 장에서 따라가는 특징점의 최대 수.
const MAX_FEATURES: usize = 160;
const WIN: i32 = 7;
const LEVELS: usize = 4;
const FB_MAX: f32 = 0.5;
const RANSAC_THRESHOLD: f64 = 1.0;
const RANSAC_ITERS: usize = 300;

/// 한 채널 그림(0–1, 인코딩한 휘도).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Gray {
    pub w: usize,
    pub h: usize,
    pub px: Vec<f32>,
}

impl Gray {
    /// 8비트 RGBA의 휘도: 선형 빛의 BT.709 휘도를 다시 인코딩한다(FilmCraft `gray_of`).
    pub(crate) fn from_rgba(w: usize, h: usize, rgba: &[u8]) -> Self {
        let table = decode_table();
        let px = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| {
                let l = 0.2126 * table[p[0] as usize] + 0.7152 * table[p[1] as usize] + 0.0722 * table[p[2] as usize];
                linear_to_srgb(l.clamp(0.0, 1.0))
            })
            .collect();
        Self { w, h, px }
    }

    #[inline]
    fn at(&self, x: i32, y: i32) -> f32 {
        let x = x.clamp(0, self.w as i32 - 1) as usize;
        let y = y.clamp(0, self.h as i32 - 1) as usize;
        self.px[y * self.w + x]
    }

    /// 쌍선형 표본(픽셀 가운데가 정수, 끝 밖은 끝 값).
    #[inline]
    fn sample(&self, x: f32, y: f32) -> f32 {
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (x0, y0) = (x0 as i32, y0 as i32);
        let a = self.at(x0, y0);
        let b = self.at(x0 + 1, y0);
        let c = self.at(x0, y0 + 1);
        let d = self.at(x0 + 1, y0 + 1);
        let top = a + (b - a) * fx;
        let bot = c + (d - c) * fx;
        top + (bot - top) * fy
    }

    /// 5탭 이항 흐림 뒤 반으로 줄이기.
    fn down(&self) -> Gray {
        let k = [1.0, 4.0, 6.0, 4.0, 1.0].map(|v: f32| v / 16.0);
        let (w, h) = (self.w, self.h);
        let mut tmp = vec![0.0f32; w * h];
        for (y, row) in tmp.chunks_mut(w).enumerate() {
            for (x, o) in row.iter_mut().enumerate() {
                *o = (0..5).map(|i| k[i] * self.at(x as i32 + i as i32 - 2, y as i32)).sum();
            }
        }
        let t = Gray { w, h, px: tmp };
        let (nw, nh) = (w.div_ceil(2).max(1), h.div_ceil(2).max(1));
        let mut px = vec![0.0f32; nw * nh];
        for (y, row) in px.chunks_mut(nw).enumerate() {
            for (x, o) in row.iter_mut().enumerate() {
                *o = (0..5)
                    .map(|i| k[i] * t.at(2 * x as i32, 2 * y as i32 + i as i32 - 2))
                    .sum();
            }
        }
        Gray { w: nw, h: nh, px }
    }

    fn pyramid(self) -> Vec<Gray> {
        let mut v = vec![self];
        while v.len() < LEVELS && v.last().is_some_and(|g| g.w >= 32 && g.h >= 32) {
            let Some(n) = v.last().map(Gray::down) else { break };
            v.push(n);
        }
        v
    }

    /// 가운데 차분 기울기.
    #[inline]
    fn grad(&self, x: i32, y: i32) -> (f32, f32) {
        (
            (self.at(x + 1, y) - self.at(x - 1, y)) * 0.5,
            (self.at(x, y + 1) - self.at(x, y - 1)) * 0.5,
        )
    }
}

/// 8비트 sRGB 값 → 선형 빛.
fn decode_table() -> &'static [f32; 256] {
    static TABLE: OnceLock<[f32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| std::array::from_fn(|i| srgb_to_linear(i as f32 / 255.0)))
}

fn point_in(poly: &[(f64, f64)], x: f64, y: f64) -> bool {
    let n = poly.len();
    let mut w = 0;
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if (a.1 <= y) != (b.1 <= y) && a.0 + (b.0 - a.0) * (y - a.1) / (b.1 - a.1) < x {
            w += if b.1 > a.1 { 1 } else { -1 };
        }
    }
    w != 0
}

fn dist_to_poly(poly: &[(f64, f64)], p: (f64, f64)) -> f64 {
    let n = poly.len();
    (0..n)
        .map(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            let d = (b.0 - a.0, b.1 - a.1);
            let l2 = d.0 * d.0 + d.1 * d.1;
            let t = if l2 > 0.0 {
                (((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1) / l2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            (p.0 - (a.0 + d.0 * t)).hypot(p.1 - (a.1 + d.1 * t))
        })
        .fold(f64::INFINITY, f64::min)
}

/// `region`(그림 픽셀의 다각형) 안의 Shi–Tomasi 모서리, 센 것부터.
fn features(g: &Gray, region: &[(f64, f64)], max: usize, min_dist: f32) -> Vec<[f32; 2]> {
    if region.len() < 3 {
        return Vec::new();
    }
    let lo = region
        .iter()
        .fold((f64::INFINITY, f64::INFINITY), |a, p| (a.0.min(p.0), a.1.min(p.1)));
    let hi = region.iter().fold((f64::NEG_INFINITY, f64::NEG_INFINITY), |a, p| {
        (a.0.max(p.0), a.1.max(p.1))
    });
    let margin = WIN + 2;
    let x0 = (lo.0.floor() as i32).max(margin);
    let y0 = (lo.1.floor() as i32).max(margin);
    let x1 = (hi.0.ceil() as i32).min(g.w as i32 - 1 - margin);
    let y1 = (hi.1.ceil() as i32).min(g.h as i32 - 1 - margin);
    if x1 <= x0 || y1 <= y0 {
        return Vec::new();
    }
    let (bw, bh) = ((x1 - x0 + 1) as usize, (y1 - y0 + 1) as usize);
    // 7×7 창의 구조 텐서의 작은 고윳값(다각형 안의 픽셀만).
    let r = 3;
    let resp: Vec<f32> = (0..bw * bh)
        .map(|i| {
            let (x, y) = (x0 + (i % bw) as i32, y0 + (i / bw) as i32);
            let p = (f64::from(x), f64::from(y));
            if !point_in(region, p.0, p.1) || dist_to_poly(region, p) < f64::from(r) {
                return 0.0;
            }
            let (mut a, mut b, mut c) = (0.0f32, 0.0f32, 0.0f32);
            for dy in -r..=r {
                for dx in -r..=r {
                    let (gx, gy) = g.grad(x + dx, y + dy);
                    a += gx * gx;
                    b += gx * gy;
                    c += gy * gy;
                }
            }
            let tr = (a + c) * 0.5;
            tr - ((a - c) * (a - c) * 0.25 + b * b).sqrt()
        })
        .collect();
    let best = resp.iter().copied().fold(0.0f32, f32::max);
    if best <= 1e-9 {
        return Vec::new();
    }
    let thr = best * 0.01;
    // 3×3 극대만.
    let mut cand: Vec<(f32, i32, i32)> = Vec::new();
    for yy in 1..bh.saturating_sub(1) {
        for xx in 1..bw.saturating_sub(1) {
            let v = resp[yy * bw + xx];
            if v < thr {
                continue;
            }
            let mut is_max = true;
            'n: for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    if (dx != 0 || dy != 0) && resp[(yy as i32 + dy) as usize * bw + (xx as i32 + dx) as usize] > v {
                        is_max = false;
                        break 'n;
                    }
                }
            }
            if is_max {
                cand.push((v, x0 + xx as i32, y0 + yy as i32));
            }
        }
    }
    cand.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut out: Vec<[f32; 2]> = Vec::new();
    let md2 = min_dist * min_dist;
    for (_, x, y) in cand {
        let p = [x as f32, y as f32];
        if out.iter().all(|q| (q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2) >= md2) {
            out.push(p);
            if out.len() >= max {
                break;
            }
        }
    }
    out
}

/// 피라미드 Lucas–Kanade: `a`의 `p`가 `b`에서 간 곳.
fn lk(pa: &[Gray], pb: &[Gray], p: [f32; 2]) -> Option<[f32; 2]> {
    let levels = pa.len().min(pb.len());
    let mut d = [0.0f32; 2];
    for lvl in (0..levels).rev() {
        let s = (1u32 << lvl) as f32;
        let (a, b) = (&pa[lvl], &pb[lvl]);
        let (px, py) = (p[0] / s, p[1] / s);
        let n = (2 * WIN + 1) as usize;
        let mut tpl = Vec::with_capacity(n * n);
        let mut grads = Vec::with_capacity(n * n);
        let (mut gxx, mut gxy, mut gyy) = (0.0f32, 0.0f32, 0.0f32);
        for wy in -WIN..=WIN {
            for wx in -WIN..=WIN {
                let (x, y) = (px + wx as f32, py + wy as f32);
                let ix = (a.sample(x + 1.0, y) - a.sample(x - 1.0, y)) * 0.5;
                let iy = (a.sample(x, y + 1.0) - a.sample(x, y - 1.0)) * 0.5;
                gxx += ix * ix;
                gxy += ix * iy;
                gyy += iy * iy;
                tpl.push(a.sample(x, y));
                grads.push((ix, iy));
            }
        }
        let det = gxx * gyy - gxy * gxy;
        if det < 1e-7 {
            return None;
        }
        let mut v = [0.0f32; 2];
        for _ in 0..30 {
            let (mut bx, mut by) = (0.0f32, 0.0f32);
            let mut k = 0;
            for wy in -WIN..=WIN {
                for wx in -WIN..=WIN {
                    let (x, y) = (px + wx as f32 + d[0] + v[0], py + wy as f32 + d[1] + v[1]);
                    let diff = tpl[k] - b.sample(x, y);
                    let (ix, iy) = grads[k];
                    bx += diff * ix;
                    by += diff * iy;
                    k += 1;
                }
            }
            let ex = (gyy * bx - gxy * by) / det;
            let ey = (gxx * by - gxy * bx) / det;
            v[0] += ex;
            v[1] += ey;
            if ex * ex + ey * ey < 1e-6 {
                break;
            }
        }
        d = [d[0] + v[0], d[1] + v[1]];
        if lvl > 0 {
            d = [d[0] * 2.0, d[1] * 2.0];
        }
    }
    let q = [p[0] + d[0], p[1] + d[1]];
    let (w, h) = (pa[0].w as f32, pa[0].h as f32);
    (q[0].is_finite() && q[1].is_finite() && q[0] >= 0.0 && q[1] >= 0.0 && q[0] < w && q[1] < h).then_some(q)
}

/// `src` → `dst`의 최소 제곱 사상: 이동만(`similarity`가 아니면, 평균 변위) 또는 유사 변환(2차원 Procrustes).
fn fit_ls(similarity: bool, src: &[(f64, f64)], dst: &[(f64, f64)]) -> Option<Affine> {
    let n = src.len();
    if n == 0 || (similarity && n < 2) {
        return None;
    }
    let inv = 1.0 / n as f64;
    let mean = |v: &[(f64, f64)]| {
        let s = v.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0, a.1 + p.1));
        (s.0 * inv, s.1 * inv)
    };
    let (cs, cd) = (mean(src), mean(dst));
    if !similarity {
        return Some(translate(cd.0 - cs.0, cd.1 - cs.1));
    }
    let (mut sa, mut sb, mut ss) = (0.0, 0.0, 0.0);
    for (s, d) in src.iter().zip(dst) {
        let (x, y) = (s.0 - cs.0, s.1 - cs.1);
        let (u, v) = (d.0 - cd.0, d.1 - cd.1);
        sa += x * u + y * v;
        sb += x * v - y * u;
        ss += x * x + y * y;
    }
    if ss < 1e-12 {
        return None;
    }
    let (a, b) = (sa / ss, sb / ss);
    let lin = [a, b, -b, a, 0.0, 0.0];
    let t = apply(&lin, cs);
    Some([a, b, -b, a, cd.0 - t.0, cd.1 - t.1])
}

/// RANSAC용 정해진 난수(xorshift).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// RANSAC 뒤 들어맞는 점들로 다시 맞춘 사상과 들어맞는 점의 수.
fn fit_robust(similarity: bool, src: &[(f64, f64)], dst: &[(f64, f64)]) -> Option<(Affine, usize)> {
    let n = src.len();
    let k = if similarity { 2 } else { 1 };
    if n < k {
        return None;
    }
    let dist = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1);
    let inliers_of = |m: &Affine| -> Vec<usize> {
        (0..n)
            .filter(|&i| dist(apply(m, src[i]), dst[i]) < RANSAC_THRESHOLD)
            .collect()
    };
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ n as u64);
    let mut best: Vec<usize> = Vec::new();
    for _ in 0..RANSAC_ITERS {
        let i = rng.below(n);
        let mut idx = vec![i];
        if k == 2 {
            let mut j = rng.below(n);
            let mut guard = 0;
            while (j == i || dist(src[j], src[i]) < 4.0) && guard < 16 {
                j = rng.below(n);
                guard += 1;
            }
            if j == i {
                continue;
            }
            idx.push(j);
        }
        let (s, d): (Vec<_>, Vec<_>) = idx.iter().map(|&q| (src[q], dst[q])).unzip();
        let Some(m) = fit_ls(similarity, &s, &d) else { continue };
        let inl = inliers_of(&m);
        if inl.len() > best.len() {
            best = inl;
            if best.len() == n {
                break;
            }
        }
    }
    if best.len() < k {
        return None;
    }
    // 들어맞는 점들로 다시 맞추고, 한 번 더.
    for _ in 0..2 {
        let (s, d): (Vec<_>, Vec<_>) = best.iter().map(|&q| (src[q], dst[q])).unzip();
        let m = fit_ls(similarity, &s, &d)?;
        let inl = inliers_of(&m);
        if inl.len() < best.len() {
            break;
        }
        best = inl;
    }
    let (s, d): (Vec<_>, Vec<_>) = best.iter().map(|&q| (src[q], dst[q])).unzip();
    fit_ls(similarity, &s, &d).map(|m| (m, best.len()))
}

/// `region` 안의 그림이 `a`에서 `b`로 움직인 사상(`a`의 픽셀 → `b`의 픽셀). 따라갈 점이 모자라면 `None`.
fn track_step(a: &[Gray], b: &[Gray], region: &[(f64, f64)], similarity: bool) -> Option<Affine> {
    let feats = features(&a[0], region, MAX_FEATURES, 5.0);
    if feats.len() < 3 {
        return None;
    }
    let (src, dst): (Vec<_>, Vec<_>) = feats
        .iter()
        .filter_map(|&p| {
            let q = lk(a, b, p)?;
            let back = lk(b, a, q)?;
            let fb = ((back[0] - p[0]).powi(2) + (back[1] - p[1]).powi(2)).sqrt();
            (fb < FB_MAX).then(|| ((f64::from(p[0]), f64::from(p[1])), (f64::from(q[0]), f64::from(q[1]))))
        })
        .unzip();
    let (transform, inliers) = fit_robust(similarity, &src, &dst)?;
    (inliers >= 3).then_some(transform)
}

/// `items`를 CPU 수만큼 나눠 동시에 `f`한다(순서는 그대로).
pub(crate) fn par_map<T: Sync, U: Send>(items: &[T], f: impl Fn(&T) -> U + Sync) -> Vec<U> {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let chunk = items.len().div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        let handles: Vec<_> = items
            .chunks(chunk)
            .map(|part| {
                let f = &f;
                scope.spawn(move || part.iter().map(f).collect::<Vec<U>>())
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("analysis thread"))
            .collect()
    })
}

/// 한 번에 읽어 피라미드를 짓고 따라가는 장 수(그 앞 묶음의 마지막 장 하나를 더 둔다).
const BLOCK: usize = 64;

/// 이웃한 장 사이의 움직임들(`frames`의 장 k → k + 1, 분석 픽셀). 읽지 못한 장이나 따라가지 못한 쌍은 그대로(항등)다.
fn steps(frames: impl Iterator<Item = Gray>, similarity: bool) -> Vec<Affine> {
    let mut frames = frames.peekable();
    let mut out = Vec::new();
    let mut carried: Option<Vec<Gray>> = None;
    while frames.peek().is_some() {
        let block: Vec<Gray> = frames.by_ref().take(BLOCK).collect();
        let fresh = par_map(&block, |g| g.clone().pyramid());
        let mut levels: Vec<Vec<Gray>> = Vec::with_capacity(fresh.len() + 1);
        levels.extend(carried.take());
        levels.extend(fresh);
        let pairs: Vec<usize> = (0..levels.len().saturating_sub(1)).collect();
        out.extend(par_map(&pairs, |&i| {
            let (a, b) = (&levels[i], &levels[i + 1]);
            if a[0].w != b[0].w || a[0].h != b[0].h {
                return IDENTITY;
            }
            let (w, h, m) = (a[0].w as f64, a[0].h as f64, 8.0);
            let region = [(m, m), (w - m, m), (w - m, h - m), (m, h - m)];
            track_step(a, b, &region, similarity).unwrap_or(IDENTITY)
        }));
        carried = levels.pop();
    }
    out
}

// ------------------------------------------------------------------ 안정기의 길(FilmCraft `temporal.rs`)

/// 분석한 클립의 카메라 움직임: 이웃한 장 사이의 사상(분석 픽셀)과 분석한 그림의 크기.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Path {
    pub w: usize,
    pub h: usize,
    pub steps: Vec<Affine>,
}

/// 유사 변환의 (x 이동, y 이동, 각, 로그 배율).
fn decompose(m: &Affine) -> [f64; 4] {
    let s = (m[0] * m[0] + m[1] * m[1]).sqrt().max(1e-9);
    [m[4], m[5], m[1].atan2(m[0]), s.ln()]
}

fn compose(p: [f64; 4]) -> Affine {
    let s = p[3].exp();
    let (sn, cs) = p[2].sin_cos();
    [s * cs, s * sn, -s * sn, s * cs, p[0], p[1]]
}

/// 안정기가 쓰는 가장 넓은 가우스 흐림(σ, 프레임): 60fps의 50초.
const MAX_SMOOTH_SIGMA: f64 = 3_000.0;

/// 장마다의 보정(지금 장의 픽셀 → 안정된 픽셀, 분석 픽셀): 쌓은 움직임을 가우스로 고르거나(`smooth_frames` = σ)
/// 평균으로 고정한(`no_motion`) 길 ∘ 원래 길⁻¹.
pub(crate) fn corrections(path: &Path, smooth_frames: f64, no_motion: bool, preserve_scale: bool) -> Vec<Affine> {
    let n = path.steps.len() + 1;
    let (cxp, cyp) = (path.w as f64 / 2.0, path.h as f64 / 2.0);
    let to_c = translate(-cxp, -cyp);
    let from_c = translate(cxp, cyp);
    let mut cum = vec![IDENTITY; n];
    for k in 1..n {
        cum[k] = then(path.steps[k - 1], cum[k - 1]);
    }
    let mut params: Vec<[f64; 4]> = cum.iter().map(|c| decompose(&then(to_c, then(*c, from_c)))).collect();
    for k in 1..n {
        let d = params[k][2] - params[k - 1][2];
        let wrap = (d / std::f64::consts::TAU).round() * std::f64::consts::TAU;
        params[k][2] -= wrap;
    }
    let smoothed: Vec<[f64; 4]> = if no_motion {
        let sum = params
            .iter()
            .fold([0.0; 4], |a, p| [a[0] + p[0], a[1] + p[1], a[2] + p[2], a[3] + p[3]]);
        vec![sum.map(|v| v / n as f64); n]
    } else {
        let sigma = if smooth_frames.is_nan() {
            0.01
        } else {
            smooth_frames.clamp(0.01, MAX_SMOOTH_SIGMA)
        };
        let r = (sigma * 3.0).ceil() as isize;
        (0..n as isize)
            .map(|k| {
                let mut acc = [0.0; 4];
                let mut ws = 0.0;
                for j in -r..=r {
                    let i = (k + j).clamp(0, n as isize - 1) as usize;
                    let w = (-(j as f64).powi(2) / (2.0 * sigma * sigma)).exp();
                    for c in 0..4 {
                        acc[c] += params[i][c] * w;
                    }
                    ws += w;
                }
                acc.map(|v| v / ws)
            })
            .collect()
    };
    (0..n)
        .map(|k| {
            let mut sp = smoothed[k];
            if preserve_scale {
                sp[3] = params[k][3];
            }
            let raw = compose(params[k]);
            let sm = compose(sp);
            let corr = inverse(&raw).map_or(IDENTITY, |ri| then(sm, ri));
            then(from_c, then(corr, to_c))
        })
        .collect()
}

/// 보정이 드러내는 가장자리를 가리는 가장 작은 가운데 둘레 확대(1 이상, `max`까지).
pub(crate) fn cover_scale(corr: &Affine, w: f64, h: f64, max: f64) -> f64 {
    let Some(inv) = inverse(corr) else { return 1.0 };
    let (cx, cy) = (w / 2.0, h / 2.0);
    let covered = |z: f64| {
        [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)].iter().all(|&(x, y)| {
            let q = apply(&inv, (cx + (x - cx) / z, cy + (y - cy) / z));
            q.0 >= -0.5 && q.1 >= -0.5 && q.0 <= w + 0.5 && q.1 <= h + 0.5
        })
    };
    if covered(1.0) {
        return 1.0;
    }
    let (mut lo, mut hi) = (1.0, max.max(1.0));
    if !covered(hi) {
        return hi;
    }
    for _ in 0..30 {
        let mid = (lo + hi) / 2.0;
        if covered(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

/// 모든 보정의 [`cover_scale`] 가운데 가장 큰 것.
pub(crate) fn worst_cover(corr: &[Affine], w: f64, h: f64, max: f64) -> f64 {
    corr.iter().map(|c| cover_scale(c, w, h, max)).fold(1.0, f64::max)
}

// ------------------------------------------------------------------ 리프레임과 정렬

/// 기울기 에너지의 무게 중심(그림의 0–1): 가운데로 조금 기운다(FilmCraft `saliency_centroid`).
pub(crate) fn saliency_centroid(g: &Gray) -> (f32, f32) {
    let (w, h) = (g.w, g.h);
    let (mut sx, mut sy, mut sw) = (0.0f64, 0.0f64, 0.0f64);
    for y in 1..h.saturating_sub(1) {
        for x in 1..w.saturating_sub(1) {
            let gx = g.px[y * w + x + 1] - g.px[y * w + x - 1];
            let gy = g.px[(y + 1) * w + x] - g.px[(y - 1) * w + x];
            let (u, v) = (x as f32 / w as f32 - 0.5, y as f32 / h as f32 - 0.5);
            let bias = 1.0 - (u * u + v * v) * 0.8;
            let e = f64::from((gx * gx + gy * gy) * bias.max(0.1));
            let e = e * e;
            sx += e * x as f64;
            sy += e * y as f64;
            sw += e;
        }
    }
    if sw <= 1e-12 {
        return (0.5, 0.5);
    }
    (((sx / sw + 0.5) / w as f64) as f32, ((sy / sw + 0.5) / h as f64) as f32)
}

/// 투명도가 0.01보다 큰 픽셀들의 경계 상자 `[x0, x1, y0, y1]`(끝은 마지막 픽셀 다음). 그런 픽셀이 없으면 `None`.
pub(crate) fn alpha_box(w: usize, rgba: &[u8]) -> Option<[u32; 4]> {
    let mut b = [u32::MAX, 0, u32::MAX, 0];
    for (y, row) in rgba.chunks_exact(w * 4).enumerate() {
        let mut xs = row
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .filter(|(_, p)| p[3] > 2)
            .map(|(x, _)| x as u32);
        if let Some(first) = xs.next() {
            let last = xs.next_back().unwrap_or(first);
            b = [b[0].min(first), b[1].max(last + 1), b[2].min(y as u32), y as u32 + 1];
        }
    }
    (b[0] != u32::MAX).then_some(b)
}

// ------------------------------------------------------------------ 클립 읽기와 결과 보관

/// 효과 목록이 분석하는 클립: 결과를 찾는 열쇠와 그 장을 읽는 법.
pub(crate) struct Source<'a> {
    plan: &'a RenderPlan,
    clip: &'a Clip,
    /// 원본(경로·번호), 클립이 읽는 구간들, 원본 크기에서 나온 열쇠.
    pub key: u64,
    /// 원본의 보이는 크기와, 투명도가 있는지.
    pub size: (u32, u32),
    pub alpha: bool,
}

/// 계획의 `fx`번 효과 목록이 분석하는 클립(그 목록에 분석하는 효과가 있어야 클립을 안다).
pub(crate) fn source(plan: &RenderPlan, fx: usize) -> Option<Source<'_>> {
    let clip = &plan.stamps.get(fx)?.as_ref()?.clip;
    let rate = plan.output.frame_rate;
    let asset = plan.asset(clip.source(rate))?;
    // 조정 레이어는 자기 그림이 없다(그 효과들을 걸지 않는다).
    if asset.info.synthetic == Some(katarina_core::Synthetic::Adjustment) {
        return None;
    }
    let video = asset.info.video.as_ref()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (asset.id, &asset.info.path, video.width, video.height).hash(&mut h);
    format!("{:?}", clip_frames(clip, rate)).hash(&mut h);
    Some(Source {
        plan,
        clip,
        key: h.finish(),
        size: (video.width, video.height),
        alpha: video.has_alpha() || asset.info.kind != katarina_core::MediaKind::Movie,
    })
}

/// 2 이상의 짝수로 반올림.
fn even(v: f64) -> u32 {
    ((v / 2.0).round() as u32 * 2).max(2)
}

/// 계획 `plan`의 클립 `clip`의 장들을 처음부터 `size` 크기의 RGBA로 읽어 차례로 돌려준다(읽지 못하거나 `stop`이
/// 참이 되면 거기서 끝난다). 장면 편집 감지도 쓴다.
pub(crate) fn read_frames<'a>(
    tools: &FfmpegTools,
    plan: &RenderPlan,
    clip: &Clip,
    size: (u32, u32),
    stop: Stop<'a>,
) -> Result<Frames<'a>, String> {
    let rate = plan.output.frame_rate;
    let segments = clip_frames(clip, rate);
    // 클립만 그리는 계획: 효과 목록이 없어 이 분석을 다시 부르지 않는다.
    let plan = RenderPlan {
        output: OutputSettings {
            width: size.0,
            height: size.1,
            ..plan.output
        },
        total_frames: clip.frames,
        segments: segments.clone(),
        audio: Vec::new(),
        stacks: Vec::new(),
        animations: Vec::new(),
        looks: Vec::new(),
        clocks: Vec::new(),
        stamps: Vec::new(),
        transparent: false,
        ..plan.clone()
    };
    let mut command = video_command(tools, &plan, &segments, size)?;
    command.stderr(Stdio::null());
    let mut child = command.spawn().map_err(|e| format!("could not start ffmpeg: {e}"))?;
    let stdout = child.stdout.take().ok_or("no output")?;
    let left = clip.frames.max(0) as usize;
    RUNNING.fetch_add(1, Ordering::AcqRel);
    TO_READ.fetch_add(left as u64, Ordering::AcqRel);
    changed();
    Ok(Frames {
        child,
        stdout,
        size,
        left,
        stop,
    })
}

/// 분석을 그만둘 때를 알리는 것.
pub(crate) type Stop<'a> = &'a (dyn Fn() -> bool + Sync);

/// 미리 보기가 분석을 쉬는지([`cancel`]).
static PAUSED: AtomicBool = AtomicBool::new(false);

/// 미리 보기의 분석을 그만둔다: 하던 분석을 멈추고 [`resume`]할 때까지 새로 하지 않는다. 그동안 분석하지 못한 효과는
/// 아무것도 하지 않는다. 내보내기의 분석([`prepare_until`])은 따로라 그대로 한다.
pub fn cancel() {
    PAUSED.store(true, Ordering::Release);
    changed();
}

/// [`cancel`]한 미리 보기의 분석을 다시 한다(다음에 그리는 장부터).
pub fn resume() {
    PAUSED.store(false, Ordering::Release);
    changed();
}

/// 미리 보기가 분석을 쉬고 있는지([`cancel`]한 뒤 [`resume`]하기 전).
pub fn cancelled() -> bool {
    PAUSED.load(Ordering::Acquire)
}

/// 지금 읽고 있는 분석의 수, 그 분석들이 읽은 장 수와 읽을 장 수.
static RUNNING: AtomicU64 = AtomicU64::new(0);
static READ: AtomicU64 = AtomicU64::new(0);
static TO_READ: AtomicU64 = AtomicU64::new(0);
/// 분석이 시작하거나 끝날 때 부르는 것([`on_change`]).
static CHANGED: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// 지금 클립을 분석하고 있으면 (읽은 장 수, 읽을 장 수). 분석이 끝날 때까지 그 효과를 그리는 쪽은 기다린다.
pub fn progress() -> Option<(u64, u64)> {
    (RUNNING.load(Ordering::Acquire) > 0).then(|| (READ.load(Ordering::Acquire), TO_READ.load(Ordering::Acquire)))
}

/// 분석이 시작하거나 끝날 때 `wake`를 부르게 한다(화면이 [`progress`]를 다시 보게). 처음 정한 것만 쓴다.
pub fn on_change(wake: impl Fn() + Send + Sync + 'static) {
    let _ = CHANGED.set(Box::new(wake));
}

fn changed() {
    if let Some(wake) = CHANGED.get() {
        wake();
    }
}

/// 읽고 있는 클립의 장들.
pub(crate) struct Frames<'a> {
    child: std::process::Child,
    stdout: std::process::ChildStdout,
    size: (u32, u32),
    left: usize,
    stop: Stop<'a>,
}

impl Iterator for Frames<'_> {
    type Item = Vec<u8>;

    fn next(&mut self) -> Option<Vec<u8>> {
        if self.left == 0 || (self.stop)() {
            return None;
        }
        let mut buf = vec![0u8; self.size.0 as usize * self.size.1 as usize * 4];
        match read_frame(&mut self.stdout, &mut buf) {
            Ok(true) => {
                self.left -= 1;
                READ.fetch_add(1, Ordering::AcqRel);
                Some(buf)
            }
            _ => {
                self.left = 0;
                None
            }
        }
    }
}

impl Drop for Frames<'_> {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // 마지막 분석이 끝나면 센 것을 비운다.
        if RUNNING.fetch_sub(1, Ordering::AcqRel) == 1 {
            READ.store(0, Ordering::Release);
            TO_READ.store(0, Ordering::Release);
        }
        changed();
    }
}

/// 열쇠 하나의 결과: 처음 부른 쪽이 계산하고, 그동안 부른 쪽은 기다린다. 계산하지 못했으면 [`Unfinished`].
type Slot<T> = Arc<OnceLock<Result<Arc<T>, Unfinished>>>;

/// 결과가 없는 까닭.
#[derive(Clone, Copy, PartialEq)]
enum Unfinished {
    /// 클립을 읽지 못했다(다시 해도 같다).
    Failed,
    /// 계산하던 쪽이 그만두었다(다시 하면 된다).
    Stopped,
}

/// 분석 결과들: 열쇠마다 한 번만 계산한다.
struct Cache<T>(Mutex<HashMap<u64, Slot<T>>>);

impl<T> Cache<T> {
    /// 열쇠의 결과. 없으면 `make`로 계산해 둔다. `stop`으로 그만둔 계산은 남기지 않아 다음에 다시 한다: 다른 쪽이
    /// 그만둔 것을 기다리고 있었으면 이쪽이 이어서 계산한다.
    fn get_or(&self, key: u64, stop: Stop<'_>, make: impl Fn() -> Option<T>) -> Option<Arc<T>> {
        loop {
            let slot = {
                let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
                if map.len() > 64 && !map.contains_key(&key) {
                    map.retain(|_, s| s.get().is_none());
                }
                map.entry(key).or_default().clone()
            };
            let found = slot.get_or_init(|| match make() {
                _ if stop() => Err(Unfinished::Stopped),
                Some(made) => Ok(Arc::new(made)),
                None => Err(Unfinished::Failed),
            });
            match found {
                Ok(made) => return Some(made.clone()),
                Err(Unfinished::Failed) => return None,
                Err(Unfinished::Stopped) => {
                    let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
                    if map.get(&key).is_some_and(|s| Arc::ptr_eq(s, &slot)) {
                        map.remove(&key);
                    }
                    if stop() {
                        return None;
                    }
                }
            }
        }
    }

    /// 이미 계산한 결과.
    fn get(&self, key: u64) -> Option<Arc<T>> {
        let map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        map.get(&key)?.get()?.clone().ok()
    }
}

fn key_with(key: u64, extra: impl Hash) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (key, extra).hash(&mut h);
    h.finish()
}

static PATHS: LazyLock<Cache<Path>> = LazyLock::new(|| Cache(Mutex::default()));
static CENTROIDS: LazyLock<Cache<Vec<(f32, f32)>>> = LazyLock::new(|| Cache(Mutex::default()));
static BOXES: LazyLock<Cache<Vec<Option<[u32; 4]>>>> = LazyLock::new(|| Cache(Mutex::default()));

/// 안정기가 분석한 길(이동만이면 `similarity`가 아니다).
pub(crate) fn path(key: u64, similarity: bool, detailed: bool) -> Option<Arc<Path>> {
    PATHS.get(key_with(key, (similarity, detailed)))
}

/// 리프레임이 분석한 장마다의 무게 중심.
pub(crate) fn centroids(key: u64) -> Option<Arc<Vec<(f32, f32)>>> {
    CENTROIDS.get(key)
}

/// 정렬이 분석한 장마다의 경계 상자.
pub(crate) fn boxes(key: u64) -> Option<Arc<Vec<Option<[u32; 4]>>>> {
    BOXES.get(key)
}

/// 원본 가로를 `width` 이하로 줄인 분석 크기.
pub(crate) fn analysis_size(size: (u32, u32), width: f64) -> (u32, u32) {
    let s = (width / f64::from(size.0.max(1))).min(1.0);
    (even(f64::from(size.0) * s), even(f64::from(size.1) * s))
}

/// 계획(안에 놓인 시퀀스의 계획도)의 분석하는 효과들이 쓸 결과를 미리 계산해 둔다. 이미 있으면 바로 돌아온다.
/// 읽지 못한 클립은 결과 없이 넘어간다(그 효과는 아무것도 하지 않는다). 미리 보기가 쓴다: [`cancel`]하면 그만둔다.
pub fn prepare(tools: &FfmpegTools, plan: &RenderPlan) {
    prepare_until(tools, plan, &cancelled);
}

/// [`prepare`]와 같되 `stop`이 참이 되면 그만둔다([`cancel`]과는 상관없다). 그만둔 분석은 남기지 않는다.
pub fn prepare_until(tools: &FfmpegTools, plan: &RenderPlan, stop: &(dyn Fn() -> bool + Sync)) {
    for (i, look) in plan.looks.iter().enumerate() {
        if stop() {
            return;
        }
        if !look.iter().any(|f| analysed(f.kind)) {
            continue;
        }
        let Some(src) = source(plan, i) else { continue };
        for fx in look.iter().filter(|f| f.enabled) {
            match fx.kind {
                FxKind::WarpStabilizer => {
                    let (similarity, detailed) = (fx.value(2) != 0, fx.value(8) == 1);
                    PATHS.get_or(key_with(src.key, (similarity, detailed)), stop, || {
                        let size = analysis_size(src.size, if detailed { 960.0 } else { 480.0 });
                        let frames = read_frames(tools, src.plan, src.clip, size, stop)
                            .map_err(|e| log::warn!("could not read a clip to stabilise: {e}"))
                            .ok()?;
                        let grays = frames.map(|f| Gray::from_rgba(size.0 as usize, size.1 as usize, &f));
                        Some(Path {
                            w: size.0 as usize,
                            h: size.1 as usize,
                            steps: steps(grays, similarity),
                        })
                    });
                }
                FxKind::AutoReframe => {
                    CENTROIDS.get_or(src.key, stop, || {
                        let size = analysis_size(src.size, 160.0);
                        let frames = read_frames(tools, src.plan, src.clip, size, stop)
                            .map_err(|e| log::warn!("could not read a clip to reframe: {e}"))
                            .ok()?;
                        // 긴 클립도 몇 장씩만 들고 있는다.
                        let mut frames = frames.peekable();
                        let mut out = Vec::new();
                        while frames.peek().is_some() {
                            let block: Vec<Vec<u8>> = frames.by_ref().take(BLOCK).collect();
                            out.extend(par_map(&block, |f| {
                                saliency_centroid(&Gray::from_rgba(size.0 as usize, size.1 as usize, f))
                            }));
                        }
                        Some(out)
                    });
                }
                FxKind::AutoAlign if src.alpha => {
                    BOXES.get_or(src.key, stop, || {
                        let frames = read_frames(tools, src.plan, src.clip, src.size, stop)
                            .map_err(|e| log::warn!("could not read a clip to align: {e}"))
                            .ok()?;
                        Some(frames.map(|f| alpha_box(src.size.0 as usize, &f)).collect())
                    });
                }
                _ => {}
            }
        }
    }
    for (_, inner) in &plan.nests {
        prepare_until(tools, inner, stop);
    }
}

/// 클립의 장들을 분석하는 효과인지.
fn analysed(kind: FxKind) -> bool {
    matches!(kind, FxKind::WarpStabilizer | FxKind::AutoReframe | FxKind::AutoAlign)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stopped_analysis_is_not_kept_and_whoever_waited_does_it_again() {
        let cache: Cache<u32> = Cache(Mutex::default());
        let (stopped, runs) = (AtomicBool::new(true), AtomicU64::new(0));
        let stop = || stopped.load(Ordering::Acquire);
        let make = || Some(runs.fetch_add(1, Ordering::AcqRel) as u32 + 7);
        // 그만둔 계산은 남지 않고, 다음에 다시 한다.
        assert_eq!(cache.get_or(1, &stop, make), None);
        assert!(cache.get(1).is_none());
        stopped.store(false, Ordering::Release);
        assert_eq!(cache.get_or(1, &stop, make).as_deref(), Some(&8));
        assert_eq!(cache.get_or(1, &stop, make).as_deref(), Some(&8));
        assert_eq!(runs.load(Ordering::Acquire), 2);
        // 읽지 못한 것은 남는다(다시 해도 같으니 한 번만 한다).
        let fails = AtomicU64::new(0);
        for _ in 0..2 {
            let failed = cache.get_or(2, &|| false, || {
                fails.fetch_add(1, Ordering::AcqRel);
                None
            });
            assert_eq!(failed, None);
        }
        assert_eq!(fails.load(Ordering::Acquire), 1);

        // 미리 보기가 하던 분석을 그만두면, 그것을 기다리던 내보내기가 이어서 한다.
        let (started, release, preview_off) = (AtomicBool::new(false), AtomicBool::new(false), AtomicBool::new(false));
        std::thread::scope(|s| {
            let preview = s.spawn(|| {
                cache.get_or(3, &|| preview_off.load(Ordering::Acquire), || {
                    started.store(true, Ordering::Release);
                    while !release.load(Ordering::Acquire) {
                        std::thread::yield_now();
                    }
                    Some(1)
                })
            });
            while !started.load(Ordering::Acquire) {
                std::thread::yield_now();
            }
            let export = s.spawn(|| cache.get_or(3, &|| false, || Some(2)));
            std::thread::sleep(std::time::Duration::from_millis(30));
            preview_off.store(true, Ordering::Release);
            release.store(true, Ordering::Release);
            assert_eq!(preview.join().unwrap(), None);
            assert_eq!(export.join().unwrap().as_deref(), Some(&2));
        });
        assert_eq!(cache.get(3).as_deref(), Some(&2));
    }

    /// 매끈한 얼룩과 잔무늬가 섞인 정해진 무늬(FilmCraft 시험의 `texture`).
    fn texture(u: f64, v: f64) -> f32 {
        let s = (u * 0.21).sin() * (v * 0.17).cos()
            + 0.5 * ((u + v) * 0.43).sin()
            + 0.35 * ((u * 0.9 - v * 0.6).sin() * (v * 0.75).cos());
        let h = {
            let (iu, iv) = ((u / 6.0).floor() as i64, (v / 6.0).floor() as i64);
            let mut x = (iu.wrapping_mul(73_856_093) ^ iv.wrapping_mul(19_349_663)) as u64;
            x ^= x >> 13;
            x = x.wrapping_mul(0x5bd1_e995);
            (x >> 40) as f64 / (1u64 << 24) as f64
        };
        (0.5 + 0.22 * s + 0.12 * h).clamp(0.0, 1.0) as f32
    }

    /// 무늬를 `pose`(무늬 좌표 → 그림 좌표)로 옮겨 그린 그림(2×2 표본).
    fn frame(w: usize, h: usize, pose: &Affine) -> Gray {
        let inv = inverse(pose).unwrap();
        let px = (0..w * h)
            .map(|i| {
                let mut acc = 0.0;
                for (ox, oy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                    let p = ((i % w) as f64 + ox - 0.5, (i / w) as f64 + oy - 0.5);
                    let o = apply(&inv, p);
                    acc += texture(o.0 + 200.0, o.1 + 300.0);
                }
                acc / 4.0
            })
            .collect();
        Gray { w, h, px }
    }

    fn similarity_at(t: f64) -> Affine {
        // 가운데 둘레로 조금씩 돌리고 키우며 옮긴다.
        let (s, a) = (1.0 + 0.01 * t, (1.5 * t).to_radians());
        let (sn, cs) = a.sin_cos();
        then(
            translate(80.0 + 2.6 * t, 60.0 - 1.9 * t),
            [s * cs, s * sn, -s * sn, s * cs, 0.0, 0.0],
        )
    }

    #[test]
    fn steps_follow_a_moving_picture() {
        // 이동만: 장마다 (2.6, −1.9). 유사 변환: 각과 배율까지.
        let (w, h) = (160, 120);
        let poses: Vec<Affine> = (0..4).map(|t| similarity_at(f64::from(t))).collect();
        let grays = poses.iter().map(|p| frame(w, h, p));
        let found = steps(grays.clone(), true);
        assert_eq!(found.len(), 3);
        for (k, step) in found.iter().enumerate() {
            let truth = then(poses[k + 1], inverse(&poses[k]).unwrap());
            for p in [(40.0, 30.0), (120.0, 90.0), (80.0, 60.0)] {
                let (a, b) = (apply(step, p), apply(&truth, p));
                assert!((a.0 - b.0).hypot(a.1 - b.1) < 0.3, "step {k} at {p:?}: {a:?} vs {b:?}");
            }
        }
        let moved: Vec<Affine> = (0..3).map(|t| translate(80.0 + 2.6 * f64::from(t), 60.0)).collect();
        let found = steps(moved.iter().map(|p| frame(w, h, p)), false);
        for step in &found {
            assert!((step[4] - 2.6).abs() < 0.05 && step[5].abs() < 0.05, "{step:?}");
            assert_eq!(&step[..4], &[1.0, 0.0, 0.0, 1.0]);
        }
    }

    #[test]
    fn ransac_rejects_outliers() {
        let truth = [
            1.1 * 7f64.to_radians().cos(),
            1.1 * 7f64.to_radians().sin(),
            0.0,
            0.0,
            5.0,
            -3.0,
        ];
        let truth = [truth[0], truth[1], -truth[1], truth[0], truth[4], truth[5]];
        let mut src = Vec::new();
        let mut dst = Vec::new();
        for i in 0..40 {
            let p = (f64::from(i * 37 % 100), f64::from(i * 61 % 90));
            src.push(p);
            dst.push(if i % 4 == 0 {
                (p.0 + 20.0, p.1 - 13.0)
            } else {
                apply(&truth, p)
            });
        }
        let (m, inliers) = fit_robust(true, &src, &dst).unwrap();
        assert_eq!(inliers, 30);
        for p in &src {
            let (a, b) = (apply(&m, *p), apply(&truth, *p));
            assert!((a.0 - b.0).hypot(a.1 - b.1) < 1e-6);
        }
    }

    #[test]
    fn corrections_hold_a_shaking_path_still() {
        // 장마다 ±3픽셀 흔들리는 길: "모션 없음"은 모든 장을 평균 자리로 옮기고, 부드러운 동작은 흔들림을 줄인다.
        let shake = [0.0, 3.0, -3.0, 3.0, -3.0, 0.0];
        let steps: Vec<Affine> = shake.windows(2).map(|w| translate(w[1] - w[0], 0.0)).collect();
        let path = Path { w: 100, h: 50, steps };
        let still = corrections(&path, 1.0, true, false);
        for (k, c) in still.iter().enumerate() {
            // 지금 장의 점(흔들린 자리)이 평균 자리(0)로 간다.
            let p = apply(c, (50.0 + shake[k], 25.0));
            assert!((p.0 - 50.0).abs() < 1e-9 && (p.1 - 25.0).abs() < 1e-9, "{k}: {p:?}");
        }
        let smooth = corrections(&path, 2.0, false, false);
        let left: Vec<f64> = (0..shake.len())
            .map(|k| apply(&smooth[k], (50.0 + shake[k], 25.0)).0 - 50.0)
            .collect();
        assert!(left.iter().all(|v| v.abs() < 1.5), "{left:?}");
        // 옮긴 만큼 드러난 가장자리를 가리는 확대: 3픽셀이면 가로 100에서 1 + 6/100쯤.
        let worst = worst_cover(&still, 100.0, 50.0, 4.0);
        assert!((worst - 100.0 / 94.0).abs() < 0.02, "{worst}");
        assert_eq!(worst_cover(&still, 100.0, 50.0, 1.02), 1.02);
    }

    #[test]
    fn the_saliency_centroid_finds_the_textured_side_and_the_box_its_pixels() {
        let (w, h) = (64, 36);
        let px: Vec<f32> = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f64, (i / w) as f64);
                if (x - 48.0).hypot(y - 18.0) < 8.0 {
                    texture(x * 3.0, y * 3.0)
                } else {
                    0.2
                }
            })
            .collect();
        let (u, v) = saliency_centroid(&Gray { w, h, px });
        assert!((u - 0.75).abs() < 0.05 && (v - 0.5).abs() < 0.05, "{u} {v}");
        assert_eq!(
            saliency_centroid(&Gray {
                w,
                h,
                px: vec![0.3; w * h]
            }),
            (0.5, 0.5)
        );
        let mut rgba = vec![0u8; 8 * 4 * 4];
        rgba[(2 * 8 + 3) * 4 + 3] = 255;
        rgba[(3 * 8 + 5) * 4 + 3] = 3;
        rgba[(8 + 6) * 4 + 3] = 2;
        assert_eq!(alpha_box(8, &rgba), Some([3, 6, 2, 4]));
        assert_eq!(alpha_box(8, &[0; 128]), None);
    }
}
