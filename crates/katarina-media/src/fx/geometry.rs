//! 점을 쓰는 기하 효과와 생성 효과: 모서리 고정, 오프셋, 돋보기, 소용돌이, 구형화, 기본 3D, 3D 회전, 그레이디언트,
//! 4색 그라디언트, 램프, 초점 흐림, 스페이서, 복제, 선과 레거시의 돋보기·소용돌이·램프(FilmCraft
//! `crates/render/src/vfx/distort.rs`, `effects.rs`, `vfx/stylize.rs`, `vfx/blur.rs`의 식).
//!
//! 점은 원본의 %라 원본 크기에서 `% × 폭 / 100`이 FilmCraft의 원본 픽셀이다. 좌표는 FilmCraft처럼 픽셀 `i`의 중심이
//! `i + 0.5`다.
//!
//! - 사영 변환(모서리 고정, 기본 3D, 3D 회전)과 돋보기는 `perspective`로 옮긴다(투명한 여백, 곱한 투명도).
//! - 그 밖의 휘기(소용돌이, 구형화, 복제, 지평선이 화면을 지나는 사영)는 FilmCraft의 역사상을 Rust에서 한 번 계산해
//!   지도 파일에 굽고, 이웃 넷을 `remap`으로 읽어 쌍선형 무게로 섞는다([`remap`]).
//! - 생성 효과(그레이디언트, 4색 그라디언트, 램프)는 그림을 Rust에서 FilmCraft의 f32 식 그대로 그려 굽는다.

use std::cell::OnceCell;
use std::hash::Hash;

use katarina_core::{Fx, FxKind};

use super::{Affine, WORKING, hash_of, label, num, rgb, static_mask, then, warp};

/// 지도·그림 파일의 판(계산이 바뀌면 올린다).
const VERSION: u32 = 1;

/// 이 묶음의 비디오 효과 하나의 필터. 아무것도 바꾸지 않는 값이면 `None`.
pub(super) fn video(fx: &Fx, size: (u32, u32)) -> Option<String> {
    if size.0 == 0 || size.1 == 0 {
        return None;
    }
    match fx.kind {
        FxKind::CornerPin => corner_pin(fx, size),
        FxKind::Offset => offset(fx, size),
        FxKind::Magnify | FxKind::MagnifyLegacy => magnify(fx, size),
        FxKind::Twirl | FxKind::TwirlLegacy => twirl(fx, size),
        FxKind::Spherize => spherize(fx, size),
        FxKind::Basic3d => basic_3d(fx, size),
        FxKind::Rotate3d => rotate_3d(fx, size),
        FxKind::Gradient => gradient(fx, size),
        FxKind::FourColorGradient => four_color_gradient(fx, size),
        FxKind::Ramp => ramp(fx, size),
        FxKind::FocusBlur => focus_blur(fx, size),
        FxKind::Spacer => spacer(fx, size),
        FxKind::Clone => clone(fx, size),
        FxKind::Stroke => stroke(fx, size),
        _ => None,
    }
}

/// 효과가 그림·지도 파일을 LUT 폴더에 굽는지.
pub(super) fn bakes_files(kind: FxKind) -> bool {
    matches!(
        kind,
        FxKind::CornerPin
            | FxKind::Twirl
            | FxKind::TwirlLegacy
            | FxKind::Spherize
            | FxKind::Basic3d
            | FxKind::Rotate3d
            | FxKind::Gradient
            | FxKind::FourColorGradient
            | FxKind::Ramp
            | FxKind::Clone
    )
}

/// 모든 매개변수 값(파일 이름의 해시에 넣는다).
pub(super) fn values(fx: &Fx) -> Vec<i32> {
    (0..fx.kind.params().len()).map(|i| fx.value(i)).collect()
}

/// `i`, `i + 1`번째 매개변수(원본의 % X, Y)가 가리키는 원본 좌표.
fn point(fx: &Fx, i: usize, size: (u32, u32)) -> (f64, f64) {
    (
        fx.real(i) / 100.0 * f64::from(size.0),
        fx.real(i + 1) / 100.0 * f64::from(size.1),
    )
}

/// 0xRRGGBB → 0–1(FilmCraft의 색 매개변수, 인코딩한 값).
fn unit(color: i32) -> [f32; 3] {
    rgb(color).map(|v| v as f32 / 255.0)
}

/// `h`줄 × `w`픽셀 × `bpp`바이트의 그림을 줄마다 `row`(줄 번호, 그 줄의 바이트)로 채운다(줄을 여러 스레드로 나눈다).
pub(super) fn par_rows(w: usize, h: usize, bpp: usize, row: impl Fn(usize, &mut [u8]) + Sync) -> Vec<u8> {
    let mut out = vec![0u8; w * h * bpp];
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .clamp(1, h.max(1));
    let per = h.div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        for (part, chunk) in out.chunks_mut(per * w * bpp).enumerate() {
            let row = &row;
            scope.spawn(move || {
                for (i, line) in chunk.chunks_mut(w * bpp).enumerate() {
                    row(part * per + i, line);
                }
            });
        }
    });
    out
}

// ------------------------------------------------------------------ 지도로 휘기(Recipe M)

/// 원본 좌표 `p`(픽셀 중심이 +0.5)를 FilmCraft의 `sample_bilinear`처럼 f32로 읽을 때의 (왼쪽·위 이웃의 번호 + 1, 오른쪽·
/// 아래 이웃의 무게 × 255). 이웃 둘 다 `n`개 밖이면 번호는 65535다.
fn tap(p: f64, n: u32) -> (u16, u8) {
    let p = p as f32 - 0.5;
    let i = p.floor();
    if !(-1.0..=n as f32 - 1.0).contains(&i) {
        return (u16::MAX, 0);
    }
    ((i + 1.0) as u16, ((p - i) * 255.0).round() as u8)
}

/// 결과 픽셀마다 FilmCraft의 역사상 `f`(픽셀 중심 → 원본 좌표, `None`이면 투명)로 원본을 쌍선형으로 읽는 필터
/// (FilmCraft `warp_opt` + `sample_bilinear`: 곱한 투명도로 섞고, 그림 밖의 이웃은 투명하다).
///
/// `f`는 원본 크기의 지도 파일 넷(이름은 `what`과 `values`의 해시)에 한 번 굽는다: 왼쪽·위 이웃의 번호 + 1(16비트 회색
/// X, Y; 그림 밖이면 65535)과 쌍선형 무게(8비트 회색 둘). `remap`이 이웃 넷을 읽고(번호가 그림 밖이면 투명),
/// `maskedmerge` 셋이 무게로 섞는다. 곱한 투명도는 `lut2`로 만든다(`premultiply`는 그림에 표시를 붙여 FFmpeg가
/// 가림판까지 곱한다).
pub(super) fn remap(
    what: &str,
    values: impl Hash,
    size: (u32, u32),
    f: impl Fn(f64, f64) -> Option<(f64, f64)> + Sync,
) -> String {
    let (w, h) = size;
    let stem = format!(
        "{}warp-{what}-{:016x}",
        crate::hdr::FX_PREFIX,
        hash_of((VERSION, what, values, size))
    );
    let names = ["x", "y", "u", "v"].map(|k| format!("{stem}-{k}.pgm"));
    // 픽셀마다 X(2), Y(2), 무게 x(1), 무게 y(1)바이트. 파일이 하나라도 없을 때만 계산한다.
    let cell = OnceCell::new();
    let maps = || {
        cell.get_or_init(|| {
            let taps = par_rows(w as usize, h as usize, 6, |y, line| {
                for (x, px) in line.chunks_mut(6).enumerate() {
                    let ((ix, wx), (iy, wy)) = match f(x as f64 + 0.5, y as f64 + 0.5) {
                        Some((u, v)) => (tap(u, w), tap(v, h)),
                        None => ((u16::MAX, 0), (u16::MAX, 0)),
                    };
                    px[..2].copy_from_slice(&ix.to_be_bytes());
                    px[2..4].copy_from_slice(&iy.to_be_bytes());
                    px[4] = wx;
                    px[5] = wy;
                }
            });
            let file = |max: u32, bytes: std::ops::Range<usize>| {
                let mut out = format!("P5\n{w} {h}\n{max}\n").into_bytes();
                out.extend(taps.chunks(6).flat_map(|px| px[bytes.clone()].iter().copied()));
                out
            };
            [file(65535, 0..2), file(65535, 2..4), file(255, 4..5), file(255, 5..6)]
        })
    };
    for (i, name) in names.iter().enumerate() {
        if let Err(e) = crate::hdr::write_lut(name, || maps()[i].as_slice()) {
            log::warn!("could not write {name}: {e}");
        }
    }
    let p = label();
    let [x, y, u, v] = &names;
    // 번호: 오른쪽·아래 이웃은 지도 그대로, 왼쪽·위 이웃은 하나 뺀 것(0이면 그림 밖).
    let index = |file: &str, k: char| {
        format!(
            "movie=filename={file},format=gray16le,split=3[{p}{k}1a][{p}{k}1b][{p}{k}r];\
             [{p}{k}r]lut=y='if(eq(val,0),65535,val-1)',split=2[{p}{k}0a][{p}{k}0b]"
        )
    };
    // 무게: 네 평면이 모두 그 값인 가림판.
    let weight = |file: &str, k: char| {
        format!(
            "movie=filename={file},format=gray,split=2[{p}{k}g][{p}{k}a];[{p}{k}g]{WORKING}[{p}{k}c];\
             [{p}{k}c][{p}{k}a]alphamerge"
        )
    };
    format!(
        "{},split=4[{p}s0][{p}s1][{p}s2][{p}s3];{};{};{},split=2[{p}w1][{p}w2];{}[{p}w3];\
         [{p}s0][{p}x0a][{p}y0a]remap=fill=black@0[{p}a];[{p}s1][{p}x1a][{p}y0b]remap=fill=black@0[{p}b];\
         [{p}s2][{p}x0b][{p}y1a]remap=fill=black@0[{p}c];[{p}s3][{p}x1b][{p}y1b]remap=fill=black@0[{p}d];\
         [{p}a][{p}b][{p}w1]maskedmerge=planes=15[{p}t];[{p}c][{p}d][{p}w2]maskedmerge=planes=15[{p}e];\
         [{p}t][{p}e][{p}w3]maskedmerge=planes=15,{}",
        alpha_lut("round(x*y/255)"),
        index(x, 'x'),
        index(y, 'y'),
        weight(u, 'u'),
        weight(v, 'v'),
        alpha_lut("if(y,min(round(x*255/y),255),0)")
    )
}

/// 세 색 평면을 알파와 함께 `expr`(`x`는 색, `y`는 알파)로 바꾸는 `lut2`.
pub(super) fn alpha_lut(expr: &str) -> String {
    let p = label();
    format!(
        "split=2[{p}i][{p}a];[{p}a]colorchannelmixer=rr=0:gg=0:bb=0:ra=1:ga=1:ba=1[{p}m];\
         [{p}i][{p}m]lut2=c0='{expr}':c1='{expr}':c2='{expr}'"
    )
}

// ------------------------------------------------------------------ 사영 변환(Recipe H)

/// 3×3 사영 행렬(행 우선): (x, y, 1) → (x′, y′, w′).
type H3 = [f64; 9];

/// 역행렬(수반 행렬). 거의 특이하면 `None`(FilmCraft `h_inverse`).
fn h_inverse(m: &H3) -> Option<H3> {
    let [a, b, c, d, e, f, g, h, i] = *m;
    let co = [
        e * i - f * h,
        -(d * i - f * g),
        d * h - e * g,
        -(b * i - c * h),
        a * i - c * g,
        -(a * h - b * g),
        b * f - c * e,
        -(a * f - c * d),
        a * e - b * d,
    ];
    let det = a * co[0] + b * co[1] + c * co[2];
    if det.abs() < 1e-18 {
        return None;
    }
    Some([
        co[0] / det,
        co[3] / det,
        co[6] / det,
        co[1] / det,
        co[4] / det,
        co[7] / det,
        co[2] / det,
        co[5] / det,
        co[8] / det,
    ])
}

/// (x, y)를 옮긴 자리. 무한히 먼 곳이면 `None`(FilmCraft `h_apply`).
fn h_apply(m: &H3, x: f64, y: f64) -> Option<(f64, f64)> {
    let w = m[6] * x + m[7] * y + m[8];
    if w.abs() < 1e-12 {
        return None;
    }
    Some(((m[0] * x + m[1] * y + m[2]) / w, (m[3] * x + m[4] * y + m[5]) / w))
}

/// 원본을 사영 변환 `m`(원본 좌표 → 결과 좌표)으로 옮겨 그리는 `perspective`(쌍선형, 그림 밖은 투명, [`warp`]와 같은
/// 2픽셀 여백). 여백을 두른 원본의 모서리가 카메라 뒤(동차 좌표 w ≤ 0)로 가거나, 결과 화면을 무한히 먼 곳의 선(원본의
/// 지평선)이 지나면 `perspective`가 맞게 그리지 못해 `None`이다.
fn project(m: &H3, size: (u32, u32)) -> Option<String> {
    let inv = h_inverse(m)?;
    let (w, h) = (size.0 + 4, size.1 + 4);
    let corners = [(0, 0), (w, 0), (0, h), (w, h)].map(|(x, y)| (f64::from(x) - 1.5, f64::from(y) - 1.5));
    let depth = |m: &H3, (x, y): (f64, f64)| m[6] * x + m[7] * y + m[8];
    let scale = |m: &H3| m[6].abs() * f64::from(w) + m[7].abs() * f64::from(h) + m[8].abs();
    if corners.iter().any(|c| depth(m, *c) <= 1e-9 * scale(m)) {
        return None;
    }
    let sign = depth(&inv, corners[0]).signum();
    if corners.iter().any(|c| depth(&inv, *c) * sign <= 1e-9 * scale(&inv)) {
        return None;
    }
    let points: Vec<String> = corners
        .iter()
        .enumerate()
        .map(|(i, (x, y))| {
            let (px, py) = h_apply(m, *x, *y).unwrap_or_default();
            format!("x{i}={}:y{i}={}", num(px + 1.5), num(py + 1.5))
        })
        .collect();
    Some(format!(
        "pad={w}:{h}:2:2:color=black@0,premultiply=inplace=1,perspective={}:sense=destination:interpolation=linear,\
         unpremultiply=inplace=1,crop={}:{}:2:2",
        points.join(":"),
        size.0,
        size.1
    ))
}

/// 모서리 고정(FilmCraft `corner_pin`): 원본의 네 모서리를 네 점으로 옮긴다. 사각형 밖은 투명하다.
fn corner_pin(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let (w, h) = (f64::from(size.0), f64::from(size.1));
    // FilmCraft의 사각형 차례: 왼쪽 위, 오른쪽 위, 오른쪽 아래, 왼쪽 아래.
    let q = [0, 2, 6, 4].map(|i| point(fx, i, size));
    let ident = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)];
    if q.iter().zip(ident).all(|(a, b)| (a.0 - b.0).hypot(a.1 - b.1) < 1e-6) {
        return None;
    }
    // Heckbert의 정사각형 → 사각형: (0,0), (1,0), (1,1), (0,1)이 네 점으로 간다.
    let [p0, p1, p2, p3] = q;
    let (sx, sy) = (p0.0 - p1.0 + p2.0 - p3.0, p0.1 - p1.1 + p2.1 - p3.1);
    let square = if sx.abs() < 1e-12 && sy.abs() < 1e-12 {
        [
            p1.0 - p0.0,
            p2.0 - p1.0,
            p0.0,
            p1.1 - p0.1,
            p2.1 - p1.1,
            p0.1,
            0.0,
            0.0,
            1.0,
        ]
    } else {
        let (dx1, dx2, dy1, dy2) = (p1.0 - p2.0, p3.0 - p2.0, p1.1 - p2.1, p3.1 - p2.1);
        let det = dx1 * dy2 - dx2 * dy1;
        let g = (sx * dy2 - dx2 * sy) / det;
        let hh = (dx1 * sy - sx * dy1) / det;
        [
            p1.0 - p0.0 + g * p1.0,
            p3.0 - p0.0 + hh * p3.0,
            p0.0,
            p1.1 - p0.1 + g * p1.1,
            p3.1 - p0.1 + hh * p3.1,
            p0.1,
            g,
            hh,
            1.0,
        ]
    };
    // 사각형이 한 선으로 줄면 그대로다(FilmCraft와 같다).
    let inv = h_inverse(&square)?;
    // 원본 좌표 (x, y) → 정사각형 (x/W, y/H) → 사각형.
    let m = [
        square[0] / w,
        square[1] / h,
        square[2],
        square[3] / w,
        square[4] / h,
        square[5],
        square[6] / w,
        square[7] / h,
        square[8],
    ];
    let Some(warped) = project(&m, size) else {
        return Some(remap("corner", values(fx), size, |x, y| {
            let (u, v) = h_apply(&inv, x, y)?;
            (u >= -1e-3 && v >= -1e-3 && u <= 1.0 + 1e-3 && v <= 1.0 + 1e-3).then_some((u * w, v * h))
        }));
    };
    // FilmCraft는 사각형 밖(정사각형의 −0.001–1.001 밖)을 딱 잘라 투명하게 한다(여백은 반 픽셀 번진다).
    let e = |i: usize| format!("{:e}", inv[i]);
    let cut = format!(
        "st(0,{}*(X+0.5)+{}*(Y+0.5)+{});st(1,({}*(X+0.5)+{}*(Y+0.5)+{})/ld(0));\
         st(2,({}*(X+0.5)+{}*(Y+0.5)+{})/ld(0));\
         gt(abs(ld(0)),1e-12)*gte(ld(1),-0.001)*lte(ld(1),1.001)*gte(ld(2),-0.001)*lte(ld(2),1.001)",
        e(6),
        e(7),
        e(8),
        e(0),
        e(1),
        e(2),
        e(3),
        e(4),
        e(5)
    );
    Some(format!("{warped},{}", static_mask(&cut, size)))
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// 평면에 놓인 그림을 초점 거리 `f`의 카메라(원점에서 +z를 본다)로 본 것(FilmCraft `basic_3d`, `rotate_3d`): 원본의
/// 가운데에서 (a, b)인 점은 3차원의 `c + a·u + b·v`이고, 결과 픽셀은 그 점이 화면에 비친 곳이다. 평면이 카메라 뒤인
/// 곳은 투명하다. `n`은 평면의 법선(`u × v`)이다.
fn plane(what: &str, fx: &Fx, size: (u32, u32), [u, v, n]: [[f64; 3]; 3], c: [f64; 3], f: f64) -> String {
    let (w, h) = (f64::from(size.0), f64::from(size.1));
    // 원본 좌표 (x, y, 1) → 3차원 점 P, 결과 = (W/2 + f·P.x/P.z, H/2 + f·P.y/P.z).
    let k = [0, 1, 2].map(|i| c[i] - u[i] * w / 2.0 - v[i] * h / 2.0);
    let row = |i: usize| [u[i], v[i], k[i]];
    let (px, py, pz) = (row(0), row(1), row(2));
    let m = [
        f * px[0] + w / 2.0 * pz[0],
        f * px[1] + w / 2.0 * pz[1],
        f * px[2] + w / 2.0 * pz[2],
        f * py[0] + h / 2.0 * pz[0],
        f * py[1] + h / 2.0 * pz[1],
        f * py[2] + h / 2.0 * pz[2],
        pz[0],
        pz[1],
        pz[2],
    ];
    project(&m, size).unwrap_or_else(|| {
        let nc = dot(n, c);
        remap(what, values(fx), size, |x, y| {
            let d = [x - w / 2.0, y - h / 2.0, f];
            let den = dot(n, d);
            if den.abs() < 1e-12 {
                return None;
            }
            let t = nc / den;
            if t <= 0.0 {
                return None;
            }
            let l = [d[0] * t - c[0], d[1] * t - c[1], d[2] * t - c[2]];
            Some((dot(l, u) + w / 2.0, dot(l, v) + h / 2.0))
        })
    })
}

/// 기본 3D(FilmCraft `basic_3d`): 회전축(세로축)과 기울이기(가로축)로 돌린 평면을 거리 × 10만큼 밀어 본다. 초점 거리는
/// 긴 변의 1.2배다.
fn basic_3d(fx: &Fx, size: (u32, u32)) -> Option<String> {
    if (0..3).all(|i| fx.value(i) == 0) {
        return None;
    }
    let (ss, cs) = fx.real(0).to_radians().sin_cos();
    let (st, ct) = fx.real(1).to_radians().sin_cos();
    let focal = f64::from(size.0.max(size.1)) * 1.2;
    let axes = [[cs, 0.0, -ss], [ss * st, ct, cs * st], [ss * ct, -st, cs * ct]];
    let c = [0.0, 0.0, focal + fx.real(2) * 10.0];
    Some(plane("basic3d", fx, size, axes, c, focal))
}

/// 3D 회전(FilmCraft `rotate_3d`): X, Y, Z 차례로 돌리고(R = Rz·Ry·Rx, 양의 Z는 시계 방향) Z 위치만큼 민다. 원근 100은
/// 초점 거리가 긴 변의 0.6배, 0이면 원근이 없다. 뒷면 숨기기면 뒤집힌 평면이 투명하다.
fn rotate_3d(fx: &Fx, size: (u32, u32)) -> Option<String> {
    if [0, 1, 2, 4].iter().all(|i| fx.value(*i) == 0) {
        return None;
    }
    let [(sx, cx), (sy, cy), (sz, cz)] = [0, 1, 2].map(|i| fx.real(i).to_radians().sin_cos());
    let persp = fx.real(3).clamp(0.0, 100.0);
    let f = if persp <= 0.0 {
        1e7
    } else {
        f64::from(size.0.max(size.1)) * (0.6 + (100.0 - persp) / 100.0 * 4.0)
    };
    let rx = [[1.0, 0.0, 0.0], [0.0, cx, -sx], [0.0, sx, cx]];
    let ry = [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]];
    let rz = [[cz, -sz, 0.0], [sz, cz, 0.0], [0.0, 0.0, 1.0]];
    let mul = |a: [[f64; 3]; 3], b: [[f64; 3]; 3]| {
        [0, 1, 2].map(|i| [0, 1, 2].map(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum::<f64>()))
    };
    let r = mul(rz, mul(ry, rx));
    let column = |j: usize| [r[0][j], r[1][j], r[2][j]];
    let n = column(2);
    if fx.value(5) == 1 && n[2] < 0.0 {
        return Some("lutrgb=a=0".into());
    }
    Some(plane(
        "rotate3d",
        fx,
        size,
        [column(0), column(1), n],
        [0.0, 0.0, f + fx.real(4)],
        f,
    ))
}

// ------------------------------------------------------------------ 휘기

/// 오프셋(FilmCraft `offset`): 그림을 (중심 이동 위치 − 가운데)만큼 옮기고 넘친 부분은 반대쪽으로 감는다. 옮기는 거리는
/// 온 픽셀로 반올림한다(`scroll`). 원본과 혼합하면 투명도까지 섞는다.
fn offset(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let blend = fx.real(2) / 100.0;
    let (sx, sy) = point(fx, 0, size);
    // `scroll`은 그림을 ⌈위치 × 폭⌉픽셀 옮긴다: 반 픽셀 덜 주어 소수 오차에 흔들리지 않게 한다.
    let position = |s: f64, n: u32| {
        let n = f64::from(n);
        let k = (s - n / 2.0).rem_euclid(n).round() % n;
        if k == 0.0 { 0.0 } else { (k - 0.5) / n }
    };
    let (hpos, vpos) = (position(sx, size.0), position(sy, size.1));
    if (hpos == 0.0 && vpos == 0.0) || blend >= 1.0 {
        return None;
    }
    let scroll = format!("scroll=hpos={}:vpos={}", num(hpos), num(vpos));
    if blend <= 0.0 {
        return Some(scroll);
    }
    let p = label();
    Some(format!(
        "split=2[{p}o][{p}e];[{p}e]{scroll}[{p}d];[{p}d][{p}o]blend=all_mode=normal:all_opacity={}",
        num(1.0 - blend)
    ))
}

/// 돋보기(FilmCraft `magnify`): 중앙에서 크기(반지름, 정사각형이면 반 변) 안을 확대/축소 비율만큼 키운 그림으로 바꾼다.
/// 페더는 가장자리에서 안쪽으로 그 폭만큼 번지고, 불투명도만큼 섞는다. 혼합 모드는 원래 그림과 키운 그림을 섞는다
/// (오버레이는 원래 그림이 어두운지로 고른다).
fn magnify(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let (cx, cy) = point(fx, 1, size);
    let m = (fx.real(3) / 100.0).max(0.01);
    let (r, fe, op) = (fx.real(4), fx.real(5), fx.real(6) / 100.0);
    if op <= 0.0 || (r <= 0.0 && fe > 0.0) {
        return None;
    }
    // 결과 c + δ는 원본 c + δ/m을 읽는다: 원본 q는 결과 c + m(q − c)로 간다.
    let zoom = warp([m, 0.0, 0.0, m, cx * (1.0 - m), cy * (1.0 - m)], size);
    let (dx, dy) = (format!("(X+0.5-{})", num(cx)), format!("(Y+0.5-{})", num(cy)));
    let d = if fx.value(0) == 1 {
        format!("max(abs{dx},abs{dy})")
    } else {
        format!("hypot({dx},{dy})")
    };
    let k = if fe > 0.0 {
        format!("255*{}*clip(({}-{d})/{},0,1)", num(op), num(r), num(fe))
    } else {
        format!("255*{}*clip({}-{d}+0.5,0,1)", num(op), num(r))
    };
    let p = label();
    // 혼합: 키운 그림이 위, 원래 그림이 아래(덧셈·스크린·곱하기는 대칭이고, FilmCraft의 오버레이는 아래를 보는
    // 하드 라이트다). 투명도는 키운 그림의 것이다.
    let mode = match fx.value(7) {
        1 => "addition",
        2 => "screen",
        3 => "multiply",
        4 => "hardlight",
        _ => "",
    };
    let magnified = if mode.is_empty() {
        format!("split=2[{p}o][{p}z];[{p}z]{zoom}[{p}m]")
    } else {
        format!(
            "split=3[{p}o][{p}b][{p}z];[{p}z]{zoom}[{p}g];[{p}g][{p}b]\
             blend=c0_mode={mode}:c1_mode={mode}:c2_mode={mode}:c3_mode=normal[{p}m]"
        )
    };
    Some(format!(
        "{magnified};color=c=black:s={}x{}:r=1:d=1,{WORKING},geq=r='{k}':g='{k}':b='{k}':a='{k}',\
         trim=end_frame=1[{p}k];[{p}o][{p}m][{p}k]maskedmerge=planes=15",
        size.0, size.1
    ))
}

/// 소용돌이(FilmCraft `twirl`): 중심에서 반경(짧은 변의 %) 안을 돌린다. 도는 각은 가운데에서 각도이고 반경에서 0으로
/// (거리의 제곱으로) 준다. 읽는 쪽이 시계 방향으로 돌아 그림은 반시계 방향으로 돈다.
fn twirl(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let a0 = fx.real(0).to_radians();
    let rad = fx.real(1) / 100.0 * f64::from(size.0.min(size.1));
    if fx.value(0) == 0 || rad <= 0.0 {
        return None;
    }
    let (cx, cy) = point(fx, 2, size);
    Some(remap("twirl", values(fx), size, |x, y| {
        let (dx, dy) = (x - cx, y - cy);
        let d = (dx * dx + dy * dy).sqrt();
        if d >= rad {
            return Some((x, y));
        }
        let k = 1.0 - d / rad;
        let (s, c) = (a0 * k * k).sin_cos();
        Some((cx + dx * c - dy * s, cy + dx * s + dy * c))
    }))
}

/// 구형화(FilmCraft `spherize`): 중심에서 반경 안을 구에 감는다(가운데는 두 배로 커지고 반경에서 그대로다).
fn spherize(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let r = fx.real(0);
    if r < 0.5 {
        return None;
    }
    let (cx, cy) = point(fx, 1, size);
    Some(remap("spherize", values(fx), size, |x, y| {
        let (dx, dy) = (x - cx, y - cy);
        let d = dx.hypot(dy);
        if d >= r || d < 1e-9 {
            return Some((x, y));
        }
        let n = d / r;
        let k = 1.0 - 0.5 * (1.0 - n * n).sqrt();
        Some((cx + dx * k, cy + dy * k))
    }))
}

/// 복제(FilmCraft `clone_fx`): 그림을 열 × 행의 칸(간격만큼 띄운다)에 비율을 지켜 줄여 놓는다. 교대 미러면 (열 + 행)이
/// 홀수인 칸을 좌우로 뒤집는다. 미리 흐리지 않고 쌍선형으로 읽는다(FilmCraft와 같다).
fn clone(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let (cols, rows) = (fx.value(0).clamp(1, 16) as usize, fx.value(1).clamp(1, 16) as usize);
    if cols == 1 && rows == 1 {
        return None;
    }
    let (w, h) = (f64::from(size.0), f64::from(size.1));
    let (gap, mirror) = (fx.real(2), fx.value(3) == 1);
    let tw = ((w - gap * (cols - 1) as f64) / cols as f64).max(1.0);
    let th = ((h - gap * (rows - 1) as f64) / rows as f64).max(1.0);
    let s = (tw / w).min(th / h);
    Some(remap("clone", values(fx), size, |px, py| {
        let ci = ((px / (tw + gap)).floor() as usize).min(cols - 1);
        let ri = ((py / (th + gap)).floor() as usize).min(rows - 1);
        let ox = ci as f64 * (tw + gap) + (tw - w * s) / 2.0;
        let oy = ri as f64 * (th + gap) + (th - h * s) / 2.0;
        let mut u = (px - ox) / s;
        let v = (py - oy) / s;
        if mirror && (ci + ri) % 2 == 1 {
            u = w - u;
        }
        (u >= 0.0 && v >= 0.0 && u <= w && v <= h).then_some((u, v))
    }))
}

/// 아핀 사상 `m`(원본 좌표 → 결과 좌표)으로 원본을 옮긴다. 두 배 넘게 줄이면 먼저 반씩 줄여 둔다(FilmCraft
/// `Image::transformed`의 밉 단계).
fn placed(mut m: Affine, size: (u32, u32)) -> String {
    let mut filters = Vec::new();
    let (mut mw, mut mh) = size;
    while 1.0 / m[0].hypot(m[1]).min(m[2].hypot(m[3])) >= 2.0 && mw >= 4 && mh >= 4 {
        m = then(m, [2.0, 0.0, 0.0, 2.0, 0.0, 0.0]);
        (mw, mh) = (mw / 2, mh / 2);
    }
    if (mw, mh) != size {
        filters.push(format!(
            "premultiply=inplace=1,scale={mw}:{mh}:flags=area,unpremultiply=inplace=1"
        ));
    }
    filters.push(warp(m, size));
    filters.join(",")
}

/// 스페이서(FilmCraft `spacer`): 여백(균일 간격이면 모두 왼쪽 값) 안에 비율을 지켜 줄여 가운데 놓고, 모서리를 둥글게
/// 하고, 배경을 채운다(그림 아래에 깐다).
fn spacer(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let (w, h) = (f64::from(size.0), f64::from(size.1));
    let l = fx.real(0);
    let (t, r, b) = if fx.value(4) == 1 {
        (l, l, l)
    } else {
        (fx.real(1), fx.real(2), fx.real(3))
    };
    let (radius, fill) = (fx.real(5), fx.value(6) == 1);
    if [l, t, r, b, radius].iter().all(|v| *v <= 0.0) && !fill {
        return None;
    }
    let (bw, bh) = ((w - l - r).max(1.0), (h - t - b).max(1.0));
    let s = (bw / w).min(bh / h);
    let (dw, dh) = (w * s, h * s);
    let (x0, y0) = (l + (bw - dw) / 2.0, t + (bh - dh) / 2.0);
    let mut filters = Vec::new();
    if (s, x0, y0) != (1.0, 0.0, 0.0) {
        filters.push(placed([s, 0.0, 0.0, s, x0, y0], size));
    }
    let rad = radius.min(dw.min(dh) / 2.0);
    if rad > 0.0 {
        // 둥근 사각형까지의 거리(안쪽이 음수, 픽셀 중심에서): 반 픽셀을 부드럽게 자른다.
        filters.push(static_mask(
            &format!(
                "st(0,abs(X+0.5-{})-{});st(1,abs(Y+0.5-{})-{});\
                 clip(0.5-(hypot(max(ld(0),0),max(ld(1),0))+min(max(ld(0),ld(1)),0)-{}),0,1)",
                num(x0 + dw / 2.0),
                num(dw / 2.0 - rad),
                num(y0 + dh / 2.0),
                num(dh / 2.0 - rad),
                num(rad)
            ),
            size,
        ));
    }
    if fill {
        let [r, g, b] = rgb(fx.value(7));
        let p = label();
        filters.push(format!(
            "split=2[{p}a][{p}b];[{p}b]lutrgb=r={r}:g={g}:b={b}:a=255[{p}c];[{p}c][{p}a]overlay=format=auto"
        ));
    }
    Some(filters.join(","))
}

// ------------------------------------------------------------------ 흐림·선

/// 초점 흐림(FilmCraft `focus`): 초점(방사형은 점, 선형은 각도 방향의 선)에서 초점 크기의 반 밖으로 페더만큼 가며
/// 흐려진다. 흐림 정도 a(0–1)에 따라 흐림 양 × 0.5 표준 편차의 0, 1/8, 1/4, 1/2, 1배로 흐린 그림 사이를 섞는다.
/// 초점 영역 표시는 초점 안을 빨갛게(0.35 × (1 − a)) 덮는다.
fn focus_blur(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let sigma = (fx.real(6) * 0.5).min(1024.0);
    let show = fx.value(7) == 1;
    if sigma <= 0.3 && !show {
        return None;
    }
    let (cx, cy) = point(fx, 1, size);
    let (s, c) = fx.real(3).to_radians().sin_cos();
    let (dx, dy) = (format!("(X+0.5-{})", num(cx)), format!("(Y+0.5-{})", num(cy)));
    let d = if fx.value(0) == 1 {
        format!("abs(-{dx}*{}+{dy}*{})", num(s), num(c))
    } else {
        format!("hypot({dx},{dy})")
    };
    let a = format!("clip(({d}-{})/{},0,1)", num(fx.real(4) * 0.5), num(fx.real(5).max(1.0)));
    // 프레임마다 같은 가림판 한 장: 네 평면 모두 255 × `expr`(흐림 정도는 ld(0)).
    let mask = |expr: &str| {
        format!(
            "color=c=black:s={}x{}:r=1:d=1,{WORKING},geq=r=0:g='st(0,{a});255*({expr})':b=0:a=0,\
             colorchannelmixer=rr=0:rg=1:bb=0:bg=1:aa=0:ag=1,trim=end_frame=1",
            size.0, size.1
        )
    };
    let mut filters = Vec::new();
    if sigma > 0.3 {
        let levels = [0.0, 0.125, 0.25, 0.5, 1.0];
        let p = label();
        let mut graph = format!("split=5[{p}r0][{p}c1][{p}c2][{p}c3][{p}c4]");
        for i in 1..5 {
            let (lo, hi) = (levels[i - 1], levels[i]);
            graph.push_str(&format!(
                ";[{p}c{i}]gblur=sigma={}[{p}g{i}];{}[{p}m{i}];[{p}r{}][{p}g{i}][{p}m{i}]maskedmerge=planes=15",
                num(sigma * hi),
                mask(&format!("clip((ld(0)-{})/{},0,1)", num(lo), num(hi - lo))),
                i - 1
            ));
            if i < 4 {
                graph.push_str(&format!("[{p}r{i}]"));
            }
        }
        filters.push(graph);
    }
    if show {
        let p = label();
        filters.push(format!(
            "null[{p}x];color=c=0xFF0000:s={}x{}:r=1:d=1,{WORKING},trim=end_frame=1[{p}red];{}[{p}k];\
             [{p}x][{p}red][{p}k]maskedmerge=planes=15",
            size.0,
            size.1,
            mask("(1-ld(0))*0.35")
        ));
    }
    Some(filters.join(","))
}

/// 선(FilmCraft `stroke`): 투명도가 반 넘는 곳을 안으로 보고(화면 밖은 밖), 그 가장자리를 따라 너비만큼(외부·중앙·
/// 내부) 색상으로 칠한다. FilmCraft는 정확한 유클리드 거리로 재는데, 여기서는 원판으로 넓히고(dilate) 깎아(erode)
/// 같은 띠를 얻는다: 거리 d인 픽셀의 덮임 clamp(ρ + 1 − d)를 문턱 ρ + ¼, ρ + ¾ 두 원판의 평균으로 잰다(띠 안은 정확하고
/// 끝의 앤티에일리어싱만 반 단위다). 선만이면 선만 남는다.
fn stroke(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let (width, op, only) = (fx.real(1), fx.real(3) / 100.0, fx.value(4) == 1);
    if width <= 0.0 || (op <= 0.0 && !only) {
        return None;
    }
    let position = fx.value(2);
    let rho = if position == 1 { width / 2.0 } else { width };
    let thresholds = [rho + 0.25, rho + 0.75];
    let pad = thresholds[1].floor() as u32 + 1;
    let p = label();
    let copies = if position == 1 { 4 } else { 3 };
    let mut graph = format!(
        "split=2[{p}o][{p}q];[{p}q]alphaextract,lut=y='255*gt(val,127)',pad=iw+{}:ih+{}:{pad}:{pad}:color=black,split={copies}",
        2 * pad,
        2 * pad
    );
    for i in 0..copies {
        graph.push_str(&format!("[{p}b{i}]"));
    }
    // 문턱 `t`의 원판으로 넓히거나 깎은 두 그림의 평균.
    let mut morph = |mode: &str, first: usize, out: &str| {
        for (j, t) in thresholds.iter().enumerate() {
            let r = t.floor() as u32;
            graph.push_str(&format!(
                ";color=c=black:s={0}x{0}:r=1:d=1,format=gray,geq=lum='255*lte(hypot(X-{r},Y-{r}),{1})',\
                 trim=end_frame=1[{p}{mode}s{j}];[{p}b{2}][{p}{mode}s{j}]morpho=mode={mode}:structure=first[{p}{mode}{j}]",
                2 * r + 1,
                num(*t),
                first + j
            ));
        }
        graph.push_str(&format!(";[{p}{mode}0][{p}{mode}1]blend=all_mode=average[{p}{out}]"));
    };
    // 띠: 외부는 넓힌 것 − 안, 내부는 안 − 깎은 것, 중앙은 넓힌 것 − 깎은 것.
    let band = match position {
        0 => {
            morph("dilate", 0, "v");
            format!("[{p}v][{p}b2]")
        }
        2 => {
            morph("erode", 0, "v");
            format!("[{p}b2][{p}v]")
        }
        _ => {
            morph("dilate", 0, "v");
            morph("erode", 2, "e");
            format!("[{p}v][{p}e]")
        }
    };
    let [r, g, b] = rgb(fx.value(0));
    graph.push_str(&format!(
        ";{band}blend=all_mode=subtract,crop={}:{}:{pad}:{pad},lut=y='round(val*{})'[{p}k];",
        size.0,
        size.1,
        num(op)
    ));
    if only {
        graph.push_str(&format!(
            "[{p}o]lutrgb=r={r}:g={g}:b={b}:a=255[{p}c];[{p}c][{p}k]alphamerge"
        ));
    } else {
        graph.push_str(&format!(
            "[{p}o]split=2[{p}o1][{p}o2];[{p}o1]lutrgb=r={r}:g={g}:b={b}:a=255[{p}c];[{p}c][{p}k]alphamerge[{p}s];\
             [{p}o2][{p}s]overlay=format=auto"
        ));
    }
    Some(graph)
}

// ------------------------------------------------------------------ 생성

/// 원본 크기의 그림(픽셀 중심 (x + 0.5, y + 0.5)마다 `f`가 내는 인코딩한 RGB, 불투명)을 QOI 파일에 한 번 굽고 그것을
/// 읽는 소스 필터(이름은 `what`과 `values`의 해시).
fn generated(what: &str, values: impl Hash, size: (u32, u32), f: impl Fn(f32, f32) -> [f32; 3] + Sync) -> String {
    let name = format!(
        "{}gen-{what}-{:016x}.qoi",
        crate::hdr::FX_PREFIX,
        hash_of((VERSION, what, values, size))
    );
    let draw = || {
        let rgba = par_rows(size.0 as usize, size.1 as usize, 4, |y, line| {
            for (x, px) in line.chunks_mut(4).enumerate() {
                let c = f(x as f32 + 0.5, y as f32 + 0.5);
                for k in 0..3 {
                    px[k] = (c[k].clamp(0.0, 1.0) * 255.0).round() as u8;
                }
                px[3] = 255;
            }
        });
        crate::graphic::qoi(size.0, size.1, &rgba)
    };
    if let Err(e) = crate::hdr::write_lut(&name, draw) {
        log::warn!("could not write {name}: {e}");
    }
    format!("movie=filename={name},{WORKING}")
}

/// 생성한 불투명한 그림(`image`, 소스 필터)과 원래 그림을 섞는다: 원래 그림이 `keep`(0–1)만큼 남는다(투명도도 섞는다,
/// FilmCraft `fill_over`).
fn cover(image: &str, keep: f64) -> String {
    let p = label();
    format!(
        "null[{p}o];{image}[{p}g];[{p}o][{p}g]blend=all_mode=normal:all_opacity={}",
        num(keep)
    )
}

/// FilmCraft의 `hash_u`(64비트 섞기).
fn hash_u(x: i64, y: i64, z: i64, seed: u64) -> u64 {
    let mut h = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ (z as u64).wrapping_mul(0x1656_67B1_9E37_79F9)
        ^ seed.wrapping_mul(0x27D4_EB2F_1656_67C5);
    h ^= h >> 31;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 29;
    h = h.wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^ (h >> 32)
}

/// 정수 자리의 고른 난수 0–1(FilmCraft `hash01`).
pub(super) fn hash01(x: i64, y: i64, z: i64, seed: u64) -> f32 {
    (hash_u(x, y, z, seed) >> 40) as f32 / (1u64 << 24) as f32
}

/// 그레이디언트(FilmCraft `gradient`): 시작에서 끝까지의 선형·방사형·반사·다이아몬드 그레이디언트. 분산은 픽셀마다
/// 고정 난수로 흩고, 중간점은 감마로 굽힌다. 색은 인코딩한 값끼리 섞는다.
fn gradient(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let blend = fx.real(9) as f32 / 100.0;
    if blend >= 1.0 {
        return None;
    }
    let ((sx, sy), (ex, ey)) = (point(fx, 0, size), point(fx, 3, size));
    let (sc, ec) = (unit(fx.value(2)), unit(fx.value(5)));
    let shape = fx.value(6);
    let scatter = fx.real(7) as f32 / 100.0;
    let mid = (fx.real(8) as f32 / 100.0).clamp(0.01, 0.99);
    let gamma = 0.5f32.ln() / mid.ln();
    let (vx, vy) = ((ex - sx) as f32, (ey - sy) as f32);
    let l2 = (vx * vx + vy * vy).max(1e-6);
    let l = l2.sqrt();
    let image = generated("gradient", values(fx), size, |x, y| {
        let (dx, dy) = (x - sx as f32, y - sy as f32);
        let along = (dx * vx + dy * vy) / l2;
        let across = (-dx * vy + dy * vx) / l2;
        let mut t = match shape {
            1 => (dx * dx + dy * dy).sqrt() / l,
            2 => along.abs(),
            3 => along.abs() + across.abs(),
            _ => along,
        };
        if scatter > 0.0 {
            t += (hash01(x as i64, y as i64, 0, 13) - 0.5) * scatter * 0.1;
        }
        let t = t.clamp(0.0, 1.0).powf(gamma);
        [0, 1, 2].map(|k| sc[k] + (ec[k] - sc[k]) * t)
    });
    Some(cover(&image, f64::from(blend)))
}

/// 4색 그라디언트(FilmCraft `four_color_gradient`): 네 점의 색을 거리^−(1 + 혼합/100)의 무게로 섞는다(인코딩한 값).
fn four_color_gradient(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let op = fx.real(13) / 100.0;
    if op <= 0.0 {
        return None;
    }
    let colours = [2, 5, 8, 11].map(|i| unit(fx.value(i)));
    let points = [0, 3, 6, 9].map(|i| {
        let (x, y) = point(fx, i, size);
        (x as f32, y as f32)
    });
    let e = 1.0 + fx.real(12) as f32 / 100.0;
    let image = generated("four", values(fx), size, |x, y| {
        let (mut acc, mut total) = ([0.0f32; 3], 0.0f32);
        for (c, p) in colours.iter().zip(&points) {
            let d = ((x - p.0).powi(2) + (y - p.1).powi(2)).sqrt().max(1.0);
            let weight = 1.0 / d.powf(e);
            for k in 0..3 {
                acc[k] += c[k] * weight;
            }
            total += weight;
        }
        acc.map(|v| v / total)
    });
    Some(cover(&image, 1.0 - op))
}

/// 램프(FilmCraft `ramp`): 시작에서 끝까지의 선형·방사형 램프(인코딩한 값끼리 섞는다).
fn ramp(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let blend = fx.real(7) / 100.0;
    if blend >= 1.0 {
        return None;
    }
    let ((sx, sy), (ex, ey)) = (point(fx, 0, size), point(fx, 3, size));
    let (sc, ec) = (unit(fx.value(2)), unit(fx.value(5)));
    let radial = fx.value(6) == 1;
    let (vx, vy) = (ex - sx, ey - sy);
    let len2 = (vx * vx + vy * vy).max(1e-9);
    let image = generated("ramp", values(fx), size, |x, y| {
        let (dx, dy) = (f64::from(x) - sx, f64::from(y) - sy);
        let t = if radial {
            (dx.hypot(dy) / len2.sqrt()) as f32
        } else {
            ((dx * vx + dy * vy) / len2) as f32
        }
        .clamp(0.0, 1.0);
        [0, 1, 2].map(|k| sc[k] + (ec[k] - sc[k]) * t)
    });
    Some(cover(&image, blend))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain(kind: FxKind, changes: &[(usize, i32)]) -> Option<String> {
        let mut fx = Fx::new(kind);
        for (i, v) in changes {
            fx.values[*i] = *v;
        }
        video(&fx, (64, 36))
    }

    #[test]
    fn taps_follow_filmcrafts_bilinear_sample() {
        // 픽셀 중심 10.5는 10번을 그대로(무게 0), 10.75는 10번과 11번 사이 ¼.
        assert_eq!(tap(10.5, 64), (11, 0));
        assert_eq!(tap(10.75, 64), (11, 64));
        // 그림 왼쪽 밖 반 픽셀: 왼쪽 이웃(−1)은 밖, 오른쪽 이웃(0)은 안.
        assert_eq!(tap(0.25, 64), (0, 191));
        // 오른쪽 끝: 63번과 밖(64).
        assert_eq!(tap(63.9, 64), (64, 102));
        // 둘 다 밖이거나 수가 아니면 65535.
        assert_eq!(tap(-0.6, 64).0, u16::MAX);
        assert_eq!(tap(64.6, 64).0, u16::MAX);
        assert_eq!(tap(f64::NAN, 64).0, u16::MAX);
    }

    #[test]
    fn neutral_values_do_nothing() {
        for (kind, changes) in [
            (FxKind::CornerPin, vec![]),
            (FxKind::Offset, vec![]),
            // 오른쪽으로 온 폭만큼 옮기면 그대로다.
            (FxKind::Offset, vec![(0, 15_000)]),
            (FxKind::Offset, vec![(0, 6000), (2, 1000)]),
            (FxKind::Magnify, vec![(6, 0)]),
            (FxKind::Magnify, vec![(4, 0), (5, 100)]),
            (FxKind::Twirl, vec![(0, 0)]),
            (FxKind::TwirlLegacy, vec![(1, 0)]),
            (FxKind::Spherize, vec![]),
            (FxKind::Basic3d, vec![]),
            // 원근은 돌리지 않으면 아무것도 바꾸지 않는다.
            (FxKind::Rotate3d, vec![(3, 100)]),
            (FxKind::Gradient, vec![(9, 1000)]),
            (FxKind::FourColorGradient, vec![(13, 0)]),
            (FxKind::Ramp, vec![(7, 1000)]),
            (FxKind::FocusBlur, vec![(6, 6)]),
            (FxKind::Spacer, vec![(0, 0)]),
            (FxKind::Spacer, vec![(0, 0), (1, 0), (2, 0), (3, 0), (4, 0)]),
            (FxKind::Clone, vec![(0, 1)]),
            (FxKind::Stroke, vec![(1, 0)]),
            (FxKind::Stroke, vec![(3, 0)]),
        ] {
            assert_eq!(chain(kind, &changes), None, "{kind:?} {changes:?}");
        }
    }

    #[test]
    fn projective_warps_use_perspective_unless_the_horizon_is_in_view() {
        // 오른쪽 위를 안으로 당긴 모서리 고정은 perspective: 여백의 오른쪽 위 모서리(65.5, −1.5)는 (48, 9) 둘레로 간다.
        let pin = chain(FxKind::CornerPin, &[(2, 7500), (3, 2500)]).unwrap();
        assert!(
            pin.starts_with("pad=68:40:2:2:color=black@0,premultiply=inplace=1,perspective=x0=0.009060:y0=0.226488:x1=50.388322:y1=9.931398:"),
            "{pin}"
        );
        // 그 뒤에 FilmCraft의 사각형 경계(−0.001–1.001)로 딱 자르는 가림판을 곱한다.
        assert!(pin.contains(":sense=destination:interpolation=linear,unpremultiply=inplace=1,crop=64:36:2:2,null["));
        assert!(pin.contains("gte(ld(1),-0.001)*lte(ld(1),1.001)") && pin.ends_with("c3_mode=multiply"));
        // 한 모서리를 반대쪽으로 넘기면(볼록하지 않다) 지도로 그린다.
        let crossed = chain(FxKind::CornerPin, &[(0, 12_000), (1, 12_000)]).unwrap();
        assert!(crossed.contains("movie=filename=fx-warp-corner-") && crossed.contains("remap=fill=black@0"));
        // 기본 3D 회전축 30°는 perspective, 80°로 비스듬히 보면 지평선이 화면에 들어와 지도로 그린다.
        assert!(chain(FxKind::Basic3d, &[(0, 300)]).unwrap().starts_with("pad="));
        let steep = chain(FxKind::Rotate3d, &[(1, 800)]).unwrap();
        assert!(steep.contains("fx-warp-rotate3d-"), "{steep}");
        // 뒷면 숨기기: Y 180°면 뒷면이라 투명하다.
        assert_eq!(chain(FxKind::Rotate3d, &[(1, 1800), (5, 1)]).unwrap(), "lutrgb=a=0");
        remove_files(&crossed);
        remove_files(&steep);
    }

    /// 필터가 읽는 효과 파일을 LUT 폴더에서 지운다.
    fn remove_files(chain: &str) {
        for part in chain.split("movie=filename=").skip(1) {
            let name = part.split([',', ':', '[', ';']).next().unwrap();
            let _ = std::fs::remove_file(crate::hdr::lut_dir().join(name));
        }
    }
}
