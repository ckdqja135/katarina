//! 빛 효과: 조명 및 글로우 폴더(에코 광선, 원더 글로우, 가장자리 광선, 렌즈 플레어, 볼륨 광선, 반짝임, 라이트
//! 릭), 보케 흐림, 긴 그림자, 조명 효과, 레거시 알파 광선(FilmCraft `crates/render/src/vfx/lights.rs`,
//! `vfx/blur.rs`, `vfx/stylize.rs`, `vfx/color.rs`, `gpufx.rs`의 식).
//!
//! **선형 빛**: FilmCraft는 빛을 곱한 투명도의 선형 빛(부동소수)에 더한다. 여기서는 그림을 16비트 선형 빛으로 풀고
//! 투명도를 곱해([`linear`]) 같은 계산을 한 뒤 투명도를 풀어 sRGB 8비트로 되돌린다([`straight`]). 16비트는 1을
//! 넘는 값을 담지 못하지만, 빛을 더하는 일만 남은 곳에서 1로 잘리는 것은 결과가 같다(마지막에 어차피 1로 자른다).
//! 그 앞에서 1을 넘을 수 있는 중간 값(여러 겹 더한 빛)은 [`HEADROOM`]으로 나눠 두고 마지막에 곱한다.
//!
//! **투명도 방식**: FFmpeg 9.1은 프레임에 곱한/곧은 투명도를 달고, 한쪽만 받는 필터(`premultiply`,
//! `unpremultiply`, `overlay`) 앞에서 저절로 바꾼다. 여기서 쓰는 다른 필터(`lutrgb`, `colorchannelmixer`,
//! `avgblur`, `pad`, `crop`, `blend`, `mix`, `sobel`)는 값을 그대로 두므로, 투명도를 다시 곱하거나 풀 때는 그 앞에서
//! `setparams`로 방식을 밝힌다.

use std::f32::consts::TAU;

use katarina_core::grade::{linear_to_srgb, srgb_to_linear};
use katarina_core::{Fx, FxKind, LIGHT_PARAMS, LIGHTS};

use super::geometry::{hash01, par_rows, values};
use super::image::{FROM_LINEAR16, TO_LINEAR16};
use super::motion::noise3;
use super::{Clock, hash_of, label, masked, num, rgb};

/// 1을 넘을 수 있는 빛을 16비트에 담을 때 나눠 두는 수.
const HEADROOM: f64 = 8.0;
/// 구운 파일의 판(그리는 식을 바꾸면 올린다).
const VERSION: u32 = 1;
/// 16비트 `lut`·`lutrgb`가 내는 가장 큰 값(255 × 256: 8비트에서 바꾼 1과 같다). 8비트에서 온 값을 임계값과
/// 견줄 때는 이것으로 나눈다(65535로 나누면 0.4% 작아 부드러운 계단에서 크게 어긋난다).
pub(super) const TOP: i64 = 65280;
/// 선형 값을 sRGB로 인코딩하는 `lutrgb` 식(16비트).
const ENCODE: &str = "65535*if(lte(val/65535,0.0031308),12.92*val/65535,1.055*pow(val/65535,1/2.4)-0.055)";

/// 이 묶음의 비디오 효과 하나의 필터. 아무것도 바꾸지 않는 값이면 `None`. 라이트 릭은 클립 시계가 없으면 그리지
/// 않는다.
pub(super) fn video(fx: &Fx, size: (u32, u32), clock: Option<&Clock>) -> Option<String> {
    if size.0 == 0 || size.1 == 0 {
        return None;
    }
    match fx.kind {
        FxKind::EchoGlow => echo_glow(fx, size),
        FxKind::WonderGlow => wonder_glow(fx, size),
        FxKind::EdgeGlow => Some(edge_glow(fx, size)),
        FxKind::LensFlare => lens_flare(fx, size),
        FxKind::AlphaGlow => alpha_glow(fx, size),
        FxKind::LongShadow => long_shadow(fx, size),
        FxKind::Glint => glint(fx, size),
        FxKind::VolumetricRays => volumetric_rays(fx, size),
        FxKind::BokehBlur => bokeh_blur(fx, size),
        FxKind::LightLeaks => light_leaks(fx, size, clock?),
        FxKind::LightingEffects => lighting(fx, size),
        _ => None,
    }
}

/// 효과가 필터 그래프에서 파일 이름으로 가리키는 파일을 LUT 폴더에 굽는지.
pub(super) fn bakes_files(kind: FxKind) -> bool {
    matches!(
        kind,
        FxKind::LensFlare | FxKind::BokehBlur | FxKind::LightLeaks | FxKind::LightingEffects
    )
}

// ------------------------------------------------------------------ 공통

/// 0xRRGGBB의 선형 빛(FilmCraft `lin`).
fn linear_color(color: i32) -> [f64; 3] {
    rgb(color).map(|v| f64::from(srgb_to_linear((v / 255.0) as f32)))
}

/// 8비트 곧은 투명도의 sRGB 그림을 16비트 선형 빛, 곱한 투명도로(FilmCraft의 그림).
pub(super) fn linear() -> String {
    format!("{TO_LINEAR16},premultiply=inplace=1")
}

/// 곱한 투명도의 16비트 선형 빛을 곧은 투명도의 sRGB 8비트로. 1을 넘는 색은 1로 잘린다.
pub(super) fn straight() -> String {
    format!("setparams=alpha_mode=premultiplied,unpremultiply=inplace=1,{FROM_LINEAR16}")
}

/// FilmCraft `highlights`: 인코딩한 곧은 색의 휘도가 `threshold`에서 `threshold + soft`까지 부드럽게 오르는 가중치를
/// 곱한 밝은 부분(8비트 곧은 그림을 받아 곱한 선형 16비트를 낸다).
fn highlights(threshold: f64, soft: f64) -> String {
    let s = format!("clip((val/{TOP}-{})/{},0,1)", num(threshold), num(soft));
    let weight = format!("colorchannelmixer=ar=0.2126:ag=0.7152:ab=0.0722:aa=0,lutrgb=a='65535*{s}*{s}*(3-2*{s})'");
    format!("format=gbrap16le,{},{}", masked(&weight), linear())
}

/// FilmCraft `boxes_for_gauss(sigma, 3)`: 가우시안을 흉내 내는 상자 흐림 세 번의 반지름.
fn boxes(sigma: f32) -> [usize; 3] {
    let n = 3.0f32;
    let ideal = (12.0 * sigma * sigma / n + 1.0).sqrt();
    let mut wl = ideal.floor() as i32;
    if wl % 2 == 0 {
        wl -= 1;
    }
    let wu = wl + 2;
    let m = ((12.0 * sigma * sigma - (3 * wl * wl) as f32 - 4.0 * n * wl as f32 - 3.0 * n) / (-4.0 * wl as f32 - 4.0))
        .round() as i32;
    [0, 1, 2].map(|i| ((if i < m { wl } else { wu } - 1) / 2).max(0) as usize)
}

/// 그림 밖을 0으로 보는 가우시안(FilmCraft `gaussian(…, false)`: 상자 흐림 세 번, 표준 편차는 그림 크기의 두
/// 배까지). 상자마다 반지름만큼 0을 두르고 흐린 뒤 되자른다. `planes`는 흐리는 평면(gbrap: 1 초록, 2 파랑, 4 빨강,
/// 8 투명도, 회색은 1).
fn blurred(sigma: f64, size: (u32, u32), planes: u32) -> String {
    if sigma <= 0.3 {
        return "null".into();
    }
    let cap = |n: u32| (sigma as f32).min(n.max(8) as f32 * 2.0);
    let (bx, by) = (boxes(cap(size.0)), boxes(cap(size.1)));
    // 두 축의 표준 편차는 그림 크기로 잘릴 때만 다르고, 그때는 둘 다 커서 반지름이 0인 축은 없다.
    let passes: Vec<String> = (0..3)
        .map(|i| (bx[i].min(1024) as u32, by[i].min(1024) as u32))
        .filter(|&(rx, ry)| rx > 0 && ry > 0)
        .map(|(rx, ry)| {
            format!(
                "pad={}:{}:{rx}:{ry}:color=black@0,avgblur=sizeX={rx}:sizeY={ry}:planes={planes},crop={}:{}:{rx}:{ry}",
                size.0 + 2 * rx,
                size.1 + 2 * ry,
                size.0,
                size.1
            )
        })
        .collect();
    if passes.is_empty() {
        "null".into()
    } else {
        passes.join(",")
    }
}

/// 4×4 행렬(출력 r, g, b, a ← 입력 r, g, b, a)을 곱하는 필터. `colorchannelmixer`의 계수는 ±2까지라, 더 큰 계수는
/// 나눠 곱한 뒤 `lutrgb`로 그만큼 곱한다(곱하는 수가 1보다 커서 0–1로 잘리는 곳이 같다).
fn matrix(m: [[f64; 4]; 4]) -> String {
    const C: [&str; 4] = ["r", "g", "b", "a"];
    let big = m.iter().flatten().fold(0.0f64, |a, v| a.max(v.abs()));
    let k = (big / 2.0).max(1.0);
    let terms: Vec<String> = (0..16)
        .map(|i| format!("{}{}={}", C[i / 4], C[i % 4], num(m[i / 4][i % 4] / k)))
        .collect();
    let mixer = format!("colorchannelmixer={}", terms.join(":"));
    if k > 1.0 {
        let e = format!("min(val*{},65535)", num(k));
        format!("{mixer},lutrgb=r='{e}':g='{e}':b='{e}':a='{e}'")
    } else {
        mixer
    }
}

/// 세 채널에 `gain[k]`를 곱하고 투명도를 `alpha`(r, g, b의 계수)로 하는 행렬.
fn tinted(gain: [f64; 3], from: [[f64; 3]; 3], alpha: [f64; 3]) -> [[f64; 4]; 4] {
    let row = |k: usize| {
        let r = from[k];
        [r[0] * gain[k], r[1] * gain[k], r[2] * gain[k], 0.0]
    };
    [row(0), row(1), row(2), [alpha[0], alpha[1], alpha[2], 0.0]]
}

/// FilmCraft `tint(…, c, 1)`의 행렬: 색을 휘도 × 1.5 × `c`로 바꾼다.
fn tint_rows(c: [f64; 3]) -> [[f64; 3]; 3] {
    const L: [f64; 3] = [0.2126, 0.7152, 0.0722];
    [0, 1, 2].map(|k| L.map(|l| l * 1.5 * c[k]))
}

/// 투명도를 빛의 가장 밝은 채널로(FilmCraft `add_light`는 투명한 곳을 빛의 가장 밝은 채널만큼 불투명하게 한다).
fn max_alpha() -> String {
    const ROTATE: &str = "colorchannelmixer=rr=0:rg=1:gg=0:gb=1:bb=0:br=1";
    let p = label();
    format!(
        "split=2[{p}l][{p}x];[{p}x]split=2[{p}x1][{p}x2];[{p}x2]{ROTATE}[{p}x3];[{p}x1][{p}x3]blend=all_mode=lighten,\
         split=2[{p}y1][{p}y2];[{p}y2]{ROTATE}[{p}y3];[{p}y1][{p}y3]blend=all_mode=lighten,\
         colorchannelmixer=aa=0:ar=1[{p}m];[{p}l][{p}m]blend=c3_opacity=0"
    )
}

/// 빛을 그림에 더하는 방식.
#[derive(Clone, Copy, PartialEq)]
enum Light {
    /// FilmCraft `add_light`: 색에 더하고, 투명도는 빛의 가장 밝은 채널만큼 오른다(스크린).
    Add,
    /// 색과 투명도를 스크린으로(FilmCraft `add_image`의 스크린, 빛은 1로 자른다).
    Screen,
    /// 투명한 그림에 더한다(빛만).
    Only,
}

/// 원래 그림(8비트 곧은)에 `light`(원래 그림에서 곱한 선형 16비트 빛을 만드는 필터들, 투명도는 빛의 가장 밝은
/// 채널)를 더한다.
fn lit(light: &str, how: Light) -> String {
    if how == Light::Only {
        return format!("{light},{}", straight());
    }
    let p = label();
    format!(
        "split=2[{p}o][{p}l];[{p}l]{light}[{p}g];[{p}o]{}[{p}b];{}",
        linear(),
        combine(&format!("{p}b"), &format!("{p}g"), how)
    )
}

/// 곱한 선형 16비트 그림 `[base]`에 빛 `[light]`을 더하고 곧은 8비트로 되돌린다.
fn combine(base: &str, light: &str, how: Light) -> String {
    let mode = if how == Light::Screen {
        "all_mode=screen"
    } else {
        "c0_mode=addition:c1_mode=addition:c2_mode=addition:c3_mode=screen"
    };
    format!("[{base}][{light}]blend={mode},{}", straight())
}

/// 원래 그림(8비트 곧은) 밑에 `layer`(원래 그림에서 곱한 선형 16비트 층을 만드는 필터들)를 깐다(FilmCraft `over`:
/// 그림 + 층 × (1 − 그림의 투명도)). `only`면 층만 남긴다.
fn under(layer: &str, only: bool) -> String {
    if only {
        return format!("{layer},{}", straight());
    }
    let p = label();
    format!(
        "split=2[{p}o][{p}l];[{p}l]{layer}[{p}u];[{p}o]{},split=2[{p}b][{p}t];\
         [{p}t]lutrgb=a=negval,colorchannelmixer=rr=0:gg=0:bb=0:ra=1:ga=1:ba=1[{p}k];\
         [{p}u][{p}k]blend=all_mode=multiply[{p}m];[{p}b][{p}m]blend=all_mode=addition,{}",
        linear(),
        straight()
    )
}

/// 그림을 (`x`, `y`)픽셀 민다(빈 곳은 0). 그림 크기만큼 밀면 `None`(모두 0).
fn shifted((x, y): (i64, i64), size: (u32, u32)) -> Option<String> {
    let (w, h) = (i64::from(size.0), i64::from(size.1));
    (x.abs() < w && y.abs() < h).then(|| {
        format!(
            "pad={}:{}:{}:{}:color=black@0,crop={w}:{h}:{}:{}",
            w + x.abs(),
            h + y.abs(),
            x.max(0),
            y.max(0),
            (-x).max(0),
            (-y).max(0)
        )
    })
}

/// 16비트 RGBA PAM 그림(픽셀 중심 (x + 0.5, y + 0.5)마다 `f`가 내는 0–1 값).
fn pam(size: (u32, u32), f: impl Fn(f64, f64) -> [f32; 4] + Sync) -> Vec<u8> {
    let (w, h) = (size.0 as usize, size.1 as usize);
    let mut out =
        format!("P7\nWIDTH {w}\nHEIGHT {h}\nDEPTH 4\nMAXVAL 65535\nTUPLTYPE RGB_ALPHA\nENDHDR\n").into_bytes();
    out.extend(par_rows(w, h, 8, |y, line| {
        for (x, px) in line.chunks_mut(8).enumerate() {
            let c = f(x as f64 + 0.5, y as f64 + 0.5);
            for k in 0..4 {
                let v = (c[k].clamp(0.0, 1.0) * 65535.0).round() as u16;
                px[2 * k..2 * k + 2].copy_from_slice(&v.to_be_bytes());
            }
        }
    }));
    out
}

// ------------------------------------------------------------------ 글로우

/// 에코 광선(FilmCraft `echo_glow`): 밝은 부분을 반경 × 확산^i로 흐린 메아리 여럿을 감쇠^i로 섞고, 광선 색상으로
/// 물들여 더한다(세기는 2 × 강도 / 무게의 합).
fn echo_glow(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let intensity = fx.real(4) / 100.0;
    if intensity <= 0.0 {
        return None;
    }
    let n = fx.value(1).clamp(1, 12);
    let radius = fx.real(2) * 0.5;
    let spread = fx.real(3).max(1.0);
    let decay = 1.0 - fx.real(5) / 100.0;
    let c = linear_color(fx.value(6));
    let weights: Vec<f64> = (0..n).map(|i| decay.powi(i)).collect();
    let norm = intensity / weights.iter().sum::<f64>().max(1e-6) * 2.0;
    let echoes: Vec<(f64, f64)> = weights
        .iter()
        .enumerate()
        .filter(|(_, w)| **w > 0.0)
        .map(|(i, w)| (radius * spread.powi(i as i32), w * norm))
        .collect();
    let (sum, gain) = sum_of(&echoes, size, 7);
    // 물든 빛은 휘도 × 1.5 × 색이라 가장 밝은 채널은 색의 가장 밝은 채널의 것이다.
    let brightest = c.iter().copied().fold(0.0, f64::max);
    let alpha = [0.2126, 0.7152, 0.0722].map(|l| l * 1.5 * brightest * gain);
    let light = format!(
        "{},{sum},{}",
        highlights(fx.real(0) / 100.0, 0.1),
        matrix(tinted([gain; 3], tint_rows(c), alpha))
    );
    Some(lit(&light, Light::Add))
}

/// 곱한 선형 16비트 그림을 표준 편차 `sigma`로 흐린 것들을 무게 `weight`로 더하는 필터와, 그 뒤에 곱할 수(1을 넘는
/// 합은 [`HEADROOM`]으로 나눠 두었다). `planes`는 흐리는 평면.
fn sum_of(parts: &[(f64, f64)], size: (u32, u32), planes: u32) -> (String, f64) {
    match parts {
        [] => ("lutrgb=r=0:g=0:b=0".into(), 0.0),
        [(sigma, weight)] => (blurred(*sigma, size, planes), *weight),
        _ => {
            let p = label();
            let mut out = format!(
                "split={}{}",
                parts.len(),
                (0..parts.len()).map(|i| format!("[{p}s{i}]")).collect::<String>()
            );
            for (i, (sigma, _)) in parts.iter().enumerate() {
                out += &format!(";[{p}s{i}]{}[{p}t{i}]", blurred(*sigma, size, planes));
            }
            let weights: Vec<String> = parts.iter().map(|(_, w)| num(w / HEADROOM)).collect();
            out += &format!(
                ";{}mix=inputs={}:weights='{}':scale=1",
                (0..parts.len()).map(|i| format!("[{p}t{i}]")).collect::<String>(),
                parts.len(),
                weights.join(" ")
            );
            (out, HEADROOM)
        }
    }
}

/// 원더 글로우(FilmCraft `wonder_glow`): 밝은 부분의 채도를 바꾸고(광선 색상 사용이면 그 색으로 물들이고) 반경의
/// ¼·1·3배로 흐린 셋을 0.45·0.35·0.2로 섞어 1.5 × 강도로 더한다(추가 또는 스크린).
fn wonder_glow(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let intensity = fx.real(2) / 100.0;
    if intensity <= 0.0 {
        return None;
    }
    let radius = fx.real(1) * 0.5;
    let sat = fx.real(3) / 100.0;
    const L: [f64; 3] = [0.2126, 0.7152, 0.0722];
    // 채도: l + (v − l)·sat(0 아래는 0), 1을 넘을 수 있어 HEADROOM으로 나눠 둔다.
    let saturate =
        [0, 1, 2].map(|k| [0, 1, 2].map(|j| (L[j] * (1.0 - sat) + if j == k { sat } else { 0.0 }) / HEADROOM));
    let mut light = format!(
        "{},{}",
        highlights(fx.real(0) / 100.0, 0.15),
        matrix(tinted([1.0; 3], saturate, [0.0; 3]))
    );
    if fx.value(4) == 1 {
        light += &format!(
            ",{}",
            matrix(tinted([1.0; 3], tint_rows(linear_color(fx.value(5))), [0.0; 3]))
        );
    }
    let parts = [0.25, 1.0, 3.0].map(|k| radius * k);
    let p = label();
    let gain = num(1.5 * intensity * HEADROOM);
    light += &format!(
        ",split=3[{p}a][{p}b][{p}c];[{p}a]{}[{p}x];[{p}b]{}[{p}y];[{p}c]{}[{p}z];\
         [{p}x][{p}y][{p}z]mix=inputs=3:weights='0.45 0.35 0.2':scale=1,\
         lutrgb=r='min(val*{gain},65535)':g='min(val*{gain},65535)':b='min(val*{gain},65535)',{}",
        blurred(parts[0], size, 7),
        blurred(parts[1], size, 7),
        blurred(parts[2], size, 7),
        max_alpha()
    );
    let how = if fx.value(6) == 1 { Light::Screen } else { Light::Add };
    Some(lit(&light, how))
}

/// 가장자리 광선(FilmCraft `edge_glow`): 화면 휘도의 소벨 가장자리(가장자리 임계값에서 0.1 위까지 부드럽게)를
/// 너비만큼 넓히고, 그것(0.6)과 광선 반경으로 흐린 것(1.6)을 강도만큼 광선 색상으로 더한다.
fn edge_glow(fx: &Fx, size: (u32, u32)) -> String {
    let threshold = fx.real(0) / 100.0;
    let width = fx.real(1);
    let radius = fx.real(2) * 0.5;
    let intensity = fx.real(3) / 100.0;
    let c = linear_color(fx.value(4));
    let s = format!("clip((val/{TOP}-{})/0.1,0,1)", num(threshold));
    // 곱한 선형 빛의 휘도를 인코딩하고 투명도를 한 번 더 곱한 것의 소벨(FilmCraft `edges`).
    let mut light = format!(
        "{},colorchannelmixer=rr=0:rg=0:rb=0:gr=0.2126:gg=0.7152:gb=0.0722:br=0:bg=0:bb=0,lutrgb=g='{ENCODE}',\
         setparams=alpha_mode=straight,premultiply=inplace=1,sobel=planes=1:scale=0.25,\
         lutrgb=g='65535*{s}*{s}*(3-2*{s})'",
        linear()
    );
    if width > 1.0 {
        light += &format!(",{},lutrgb=g='min(3*val,65535)'", blurred(width * 0.5, size, 1));
    }
    let (halo, gain) = if radius > 0.3 {
        let p = label();
        let w = [0.6, 1.6].map(|k| num(k * intensity / HEADROOM));
        (
            format!(
                ",split=2[{p}c][{p}h];[{p}h]{}[{p}b];[{p}c][{p}b]mix=inputs=2:weights='{} {}':scale=1",
                blurred(radius, size, 1),
                w[0],
                w[1]
            ),
            HEADROOM,
        )
    } else {
        (String::new(), 2.2 * intensity)
    };
    light += &halo;
    let from = [[0.0, 1.0, 0.0]; 3];
    let alpha = [0.0, c.iter().copied().fold(0.0, f64::max) * gain, 0.0];
    light += &format!(",{}", matrix(tinted(c.map(|v| v * gain), from, alpha)));
    lit(&light, if fx.value(5) == 1 { Light::Only } else { Light::Add })
}

/// 렌즈 플레어(FilmCraft `lens_flare`): 플레어 중심의 빛, 렌즈 유형의 고리·줄, 화면 중앙을 지나는 선 위의 고스트를
/// 플레어 색상 × 밝기 × (1 − 원본과 혼합)으로 더한다. 빛은 시간에 따라 바뀌지 않아 16비트 그림으로 한 번 굽는다.
fn lens_flare(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let k = fx.real(2) / 100.0 * (1.0 - fx.real(3) / 100.0);
    if k <= 0.0 {
        return None;
    }
    let name = format!(
        "{}flare-{:016x}.pam",
        crate::hdr::FX_PREFIX,
        hash_of((VERSION, values(fx), size))
    );
    let c = (
        fx.real(0) / 100.0 * f64::from(size.0),
        fx.real(1) / 100.0 * f64::from(size.1),
    );
    let lens = fx.value(4).clamp(0, 3);
    let tint = linear_color(fx.value(5)).map(|v| (v * k) as f32);
    let scale = f64::from(size.0.max(size.1)) * (fx.real(6) / 100.0).max(0.05);
    let ghosts = fx.real(7).clamp(0.0, 8.0) as usize;
    if let Err(e) = crate::hdr::write_lut(&name, || {
        pam(size, |x, y| {
            let mut add = flare(c, size, lens, scale, ghosts, x, y);
            for i in 0..3 {
                add[i] *= tint[i];
            }
            let a = add.iter().copied().fold(0.0f32, f32::max).clamp(0.0, 1.0);
            [add[0], add[1], add[2], a]
        })
    }) {
        log::warn!("could not write {name}: {e}");
    }
    let p = label();
    Some(format!(
        "{}[{p}b];movie=filename={name},format=gbrap16le,setparams=alpha_mode=premultiplied[{p}g];{}",
        linear(),
        combine(&format!("{p}b"), &format!("{p}g"), Light::Add)
    ))
}

/// 렌즈 플레어의 빛(물들이기 전) 한 픽셀: 중심 `c`, 렌즈 유형, 크기(픽셀), 고스트 수.
fn flare(c: (f64, f64), size: (u32, u32), lens: i32, scale: f64, ghosts: usize, px: f64, py: f64) -> [f32; 3] {
    let (mx, my) = (f64::from(size.0) / 2.0, f64::from(size.1) / 2.0);
    let core_k = [18.0, 26.0, 14.0, 22.0][lens as usize];
    let d = (px - c.0).hypot(py - c.1) / scale;
    let core = 0.35 * (-d * core_k).exp() + 0.08 * (-d * 3.0).exp();
    let mut add = [core as f32; 3];
    if lens == 1 || lens == 2 {
        let ring = (1.0 - ((d - 0.12) / 0.012).abs()).max(0.0) * 0.08;
        for (k, v) in add.iter_mut().enumerate() {
            *v += (ring * [0.6, 0.8, 1.0][k]) as f32;
        }
    }
    if lens == 3 {
        // 아나모픽: 긴 가로 줄.
        let s = (-((py - c.1).abs() / scale) * 160.0).exp() * (-((px - c.0).abs() / scale) * 2.0).exp() * 0.5;
        add[0] += s as f32 * 0.5;
        add[1] += s as f32 * 0.7;
        add[2] += s as f32;
    }
    for i in 0..ghosts {
        let t = 0.35 + i as f64 * 0.42 + f64::from(hash01(i as i64, i64::from(lens), 0, 7)) * 0.2;
        let r = 0.02 + f64::from(hash01(i as i64, i64::from(lens), 1, 7)) * 0.07;
        let hue = [[0.4, 0.6, 1.0], [1.0, 0.5, 0.3], [0.4, 1.0, 0.5], [0.9, 0.4, 1.0]][i % 4];
        let (gx, gy) = (c.0 + (mx - c.0) * 2.0 * t, c.1 + (my - c.1) * 2.0 * t);
        let dd = (px - gx).hypot(py - gy) / scale;
        let g = ((1.0 - ((dd - r) / 0.01).abs()).max(0.0) * 0.12 + if dd < r { 0.05 } else { 0.0 }) as f32;
        for k in 0..3 {
            add[k] += hue[k] * g;
        }
    }
    add
}

/// 알파 광선(FilmCraft `alpha_glow`): 투명도를 광선 × ½로 흐린 것(× 2, 1까지)만큼 그림 뒤에 빛을 깐다. 페이드
/// 아웃이면 빛이 흐린 값을 따라 줄고, 아니면 0.02를 넘는 곳에 밝기 그대로다. 끝 색상 사용이면 바깥으로 갈수록 끝
/// 색상이다.
fn alpha_glow(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let radius = fx.real(0) * 0.5;
    let bright = fx.real(1) / 255.0;
    if radius <= 0.3 || bright <= 0.0 {
        return None;
    }
    let (start, end) = (linear_color(fx.value(2)), linear_color(fx.value(3)));
    let use_end = fx.value(4) == 1;
    let g = "min(2*val/65535,1)";
    let k = if fx.value(5) == 1 {
        format!("{g}*{}", num(bright))
    } else {
        format!("gt({g},0.02)*{}", num(bright))
    };
    let channel = |i: usize| {
        let col = if use_end {
            format!("({}+{}*{g})", num(end[i]), num(start[i] - end[i]))
        } else {
            num(start[i])
        };
        format!("65535*{col}*{k}")
    };
    let layer = format!(
        "format=gbrap16le,colorchannelmixer=rr=0:ra=1:gg=0:ga=1:bb=0:ba=1,{},lutrgb=r='{}':g='{}':b='{}':a='65535*{k}'",
        blurred(radius, size, 15),
        channel(0),
        channel(1),
        channel(2)
    );
    Some(under(&layer, false))
}

/// 긴 그림자(FilmCraft `long_shadow`): 불투명한 곳(투명도 > ½)에서 각도 쪽으로 길이까지 늘인 그림자. 거리는 두 배씩
/// 늘리는 걸음으로 잰다(걸음마다 그 거리만큼 민 거리 + 걸음과 견준 작은 쪽). 페이드면 거리만큼 옅어지고, 0.6으로
/// 흐린 뒤 그림 밑에 깐다.
fn long_shadow(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let length = fx.real(1) as f32;
    if length < 0.5 {
        return None;
    }
    let only = fx.value(5) == 1;
    let opacity = fx.real(3) / 100.0;
    if opacity <= 0.0 && !only {
        return None;
    }
    let reach = length.min((size.0 + size.1) as f32);
    let angle = (fx.real(0)).to_radians();
    let (dx, dy) = (angle.sin() as f32, -angle.cos() as f32);
    // 거리 d를 TOP − d로 담는다(0은 닿지 않은 곳). 걸음마다 거리가 정수만큼 늘어 정확하다. 투명도 > ½은 8비트
    // 128부터다.
    let mut distance = format!(
        "format=gbrap16le,extractplanes=a,lut=c0='if(gt(val,{}),{TOP},0)'",
        TOP / 2
    );
    let mut step = 1.0f32;
    while step <= reach * 2.0 {
        // FilmCraft는 (x − dx·s).round()에서 읽는다: 그림 안의 자리에서는 x − ceil(dx·s − ½)이다.
        let (ox, oy) = ((dx * step - 0.5).ceil() as i64, (dy * step - 0.5).ceil() as i64);
        if let Some(shift) = shifted((ox, oy), size) {
            let p = label();
            distance += &format!(
                ",split=2[{p}a][{p}b];[{p}b]{shift},lut=c0='max(val-{},0)'[{p}c];[{p}a][{p}c]blend=all_mode=lighten",
                step as i64
            );
        }
        step *= 2.0;
    }
    let shade = if fx.value(4) == 1 {
        format!("(1-({TOP}-val)/{})", num(f64::from(length)))
    } else {
        "1".into()
    };
    let c = linear_color(fx.value(2));
    let layer = format!(
        "{distance},lut=c0='if(gte(val,{}),{TOP}*{}*{shade},0)',{},mergeplanes=format=gbrap16le,{}",
        TOP - reach.floor() as i64,
        num(opacity),
        blurred(0.6, size, 1),
        matrix(tinted(c, [[0.0, 1.0, 0.0]; 3], [0.0, 1.0, 0.0]))
    );
    Some(under(&layer, only))
}

/// 반짝임(FilmCraft `glint`): 가장 밝은 점에서 광선 수만큼의 방향(회전부터 고르게)으로 줄을 늘인다. 줄은 길이 ×
/// 0.35로 줄어드는 지수 꼬리(`streak`)이고, 색상화만큼 색상으로 물들여 강도 × 3 × 색상(채널마다 0.2 이상)으로
/// 더한다.
fn glint(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let intensity = fx.real(4) / 100.0 * 3.0;
    if intensity <= 0.0 {
        return None;
    }
    let rays = [2, 4, 6, 8][fx.value(1).clamp(0, 3) as usize];
    let length = fx.real(2) as f32;
    // 그림보다 긴 줄은 걸음만 늘린다(무게는 길이 그대로).
    let reach = length.clamp(0.0, (size.0 + size.1) as f32) * 0.35;
    let decay = (-1.0 / (length * 0.35).max(1.0)).exp();
    let rotation = (fx.real(3) as f32).to_radians();
    let p = label();
    // 줄의 합은 (1 − a)·Σ aⁿ ≤ 1이 되도록 먼저 (1 − a)를 곱한다.
    let keep = f64::from(1.0 - decay);
    let mut light = format!(
        "{},{},split={rays}{}",
        highlights(fx.real(0) / 100.0, 0.08),
        matrix(tinted(
            [keep; 3],
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            [0.0; 3]
        )),
        (0..rays).map(|i| format!("[{p}r{i}]")).collect::<String>()
    );
    for i in 0..rays {
        let angle = rotation + TAU * i as f32 / rays as f32;
        light += &format!(
            ";[{p}r{i}]{}[{p}s{i}]",
            streak((angle.cos(), angle.sin()), decay, reach, size)
        );
    }
    light += &format!(
        ";{}mix=inputs={rays}:weights='{}':scale=1",
        (0..rays).map(|i| format!("[{p}s{i}]")).collect::<String>(),
        vec![num(1.0 / HEADROOM); rays].join(" ")
    );
    let c = linear_color(fx.value(5));
    let k = fx.real(6) / 100.0;
    let tint = tint_rows(c);
    let rows = [0, 1, 2].map(|r| [0, 1, 2].map(|j| tint[r][j] * k + if r == j { 1.0 - k } else { 0.0 }));
    let gain = c.map(|v| intensity * v.max(0.2) * HEADROOM);
    let rows = if k > 0.0 {
        rows
    } else {
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
    };
    light += &format!(",{},{}", matrix(tinted(gain, rows, [0.0; 3])), max_alpha());
    Some(lit(&light, Light::Add))
}

/// FilmCraft `streak`: 그림 + Σ aⁿ·(n·`dir`만큼 민 그림)을 두 배씩 늘리는 걸음으로 더한다(걸음마다 지금까지의 합을
/// n만큼 밀어 aⁿ을 곱해 더한다). 미는 곳은 쌍선형으로 읽는다: 정수만큼 민 넷을 그 무게로 섞는다.
fn streak(dir: (f32, f32), decay: f32, reach: f32, size: (u32, u32)) -> String {
    let mut out = "null".to_string();
    let mut n = 1.0f32;
    while n < reach * 3.0 {
        let k = f64::from(decay.powf(n));
        // (x − d)에서 읽는다: 정수 부분 ceil(d)과 그 하나 아래를 소수 부분으로 섞는다.
        let taps = |d: f32| {
            let c = d.ceil();
            [(c as i64, f64::from(d - (c - 1.0))), (c as i64 - 1, f64::from(c - d))]
        };
        let mut parts: Vec<(String, f64)> = Vec::new();
        for (ox, wx) in taps(dir.0 * n) {
            for (oy, wy) in taps(dir.1 * n) {
                if wx * wy > 1e-6
                    && let Some(shift) = shifted((ox, oy), size)
                {
                    parts.push((shift, k * wx * wy));
                }
            }
        }
        if !parts.is_empty() {
            let p = label();
            out += &format!(
                ",split={}[{p}o]{}",
                parts.len() + 1,
                (0..parts.len()).map(|i| format!("[{p}t{i}]")).collect::<String>()
            );
            for (i, (shift, _)) in parts.iter().enumerate() {
                out += &format!(";[{p}t{i}]{shift}[{p}u{i}]");
            }
            out += &format!(
                ";[{p}o]{}mix=inputs={}:weights='1 {}':scale=1",
                (0..parts.len()).map(|i| format!("[{p}u{i}]")).collect::<String>(),
                parts.len() + 1,
                parts.iter().map(|(_, w)| num(*w)).collect::<Vec<_>>().join(" ")
            );
        }
        n *= 2.0;
    }
    out
}

/// 볼륨 광선(FilmCraft `volumetric_rays`): 밝은 부분을 소스 지점 쪽으로 광선 길이까지 끌어당긴 평균(멀수록 가볍게)을
/// 광선 색상 × 강도 × 2.5로 더한다. 너비 960 아래로 반씩 줄여 계산하고 늘려 되돌린다.
///
/// FilmCraft는 지점까지의 선 위 48곳(고른 간격, 무게 1 → 0.4)을 읽는다. 확대 48번은 너무 무거워(장마다 CPU 몇
/// 초, 확대표에 GB) 여기서는 지점 둘레로 확대한 그림과 섞는 걸음 여섯으로 64곳을 읽는다. 곳은 고른 비율이라 지점
/// 쪽이 성기므로 무게에 그 비율을 곱해 고른 간격처럼 펴고, 처음과 끝 자리와 무게를 맞춘다. 걸음마다 다시 읽으므로
/// 쌍선형이면 날카로운 가장자리가 걸음 수만큼 번져, 덜 흐리는 3차 보간으로 읽는다.
fn volumetric_rays(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let intensity = fx.real(4) / 100.0;
    let only = fx.value(6) == 1;
    if intensity <= 0.0 && !only {
        return None;
    }
    let length = (fx.real(3) / 100.0).clamp(0.0, 1.0);
    let mut light = highlights(fx.real(2) / 100.0, 0.1);
    let (mut w, mut h, mut down) = (size.0, size.1, 1.0);
    while w > 960 {
        (w, h) = ((w / 2).max(1), (h / 2).max(1));
        down *= 2.0;
        light += &format!(",scale={w}:{h}:flags=area");
    }
    // 지점(작은 그림의 좌표)을 ½픽셀에 맞춰, 그 자리가 가운데인 화면을 둘러 그 둘레로 확대한다.
    let centre = |v: f64, n: u32| (2.0 * v / down).round().clamp(-2.0 * f64::from(n), 4.0 * f64::from(n)) as i64;
    let (cx, cy) = (
        centre(fx.real(0) / 100.0 * f64::from(size.0), w),
        centre(fx.real(1) / 100.0 * f64::from(size.1), h),
    );
    let margin = |c: i64, n: u32| 0.max(i64::from(n) - c).max((2 - c) / 2);
    let (ox, oy) = (margin(cx, w), margin(cy, h));
    let (cw, ch) = (2 * ox + cx, 2 * oy + cy);
    light += &format!(",pad={cw}:{ch}:{ox}:{oy}:color=black@0");
    const PASSES: i32 = 6;
    let last = f64::from((1 << PASSES) - 1);
    let ratio = (1.0 - 47.0 / 48.0 * length).powf(1.0 / last);
    let fade = (1.0 - 0.6 * 47.0 / 48.0_f64).powf(1.0 / last);
    for j in 0..PASSES {
        let (f, r) = (ratio.powi(1 << j), (fade * ratio).powi(1 << j));
        if f >= 1.0 {
            break;
        }
        // v360은 (n − 1)/n만큼 덜 확대하므로 그만큼 시야각을 넓힌다.
        let fov = |n: i64| (2.0 * (f * n as f64 / (n - 1).max(1) as f64).atan()).to_degrees();
        let p = label();
        light += &format!(
            ",split=2[{p}a][{p}b];[{p}b]v360=input=flat:output=flat:ih_fov=90:iv_fov=90:h_fov={}:v_fov={}:\
             interp=cubic:w={cw}:h={ch}[{p}z];[{p}a][{p}z]mix=inputs=2:weights='{} {}':scale=1",
            num(fov(cw)),
            num(fov(ch)),
            num(1.0 / (1.0 + r)),
            num(r / (1.0 + r))
        );
    }
    light += &format!(",crop={w}:{h}:{ox}:{oy}");
    if down > 1.0 {
        light += &format!(",scale={}:{}:flags=bilinear", size.0, size.1);
    }
    let gain = linear_color(fx.value(5)).map(|v| v * intensity * 2.5);
    light += &format!(
        ",{},{}",
        matrix(tinted(
            gain,
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            [0.0; 3]
        )),
        max_alpha()
    );
    Some(lit(&light, if only { Light::Only } else { Light::Add }))
}

/// 보케 흐림(FilmCraft `bokeh`, `gpufx.rs`의 매개변수): 반지름이 12픽셀 아래가 될 때까지 반씩 줄이고, 밝은 부분을
/// 키운 뒤(1 + 6 × 명도 × 밝은 영역 임계값부터 1까지의 부드러운 계단) 조리개 모양의 고리 탭을 평균한다(가장자리
/// 픽셀 반복). 탭은 쌍선형 무게로 정수 자리의 커널에 모아 FFT 합성곱(`convolve`)으로 한 번에 더한다.
fn bokeh_blur(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let radius = fx.real(0) as f32;
    if radius < 0.5 {
        return None;
    }
    let (mut w, mut h, mut down) = (size.0, size.1, 1.0f32);
    let mut chain = linear();
    while radius / down > 12.0 && w >= 8 && h >= 8 {
        (w, h) = ((w / 2).max(1), (h / 2).max(1));
        down *= 2.0;
        chain += &format!(",scale={w}:{h}:flags=area");
    }
    let rr = radius / down;
    let sides = [0, 3, 4, 5, 6, 8][fx.value(1).clamp(0, 5) as usize];
    let rings = (rr.ceil() as u32).clamp(1, 12);
    let kernel = bokeh_kernel(sides, (fx.real(2) as f32).to_radians(), rr, rings);
    let reach = kernel.iter().map(|&(x, y, _)| x.abs().max(y.abs())).max().unwrap_or(0) as u32;
    let side = 2 * reach + 1;
    let name = format!(
        "{}bokeh-{:016x}.pam",
        crate::hdr::FX_PREFIX,
        hash_of((VERSION, values(fx), size))
    );
    let peak = kernel.iter().map(|k| k.2).fold(0.0f32, f32::max).max(1e-9);
    if let Err(e) = crate::hdr::write_lut(&name, || {
        // 합성곱은 커널을 뒤집어 더하므로 (dx, dy)에서 읽는 무게를 (−dx, −dy)에 둔다. 무게의 합은 필터가 1로 맞춘다.
        pam((side, side), |x, y| {
            let (dx, dy) = (reach as i32 - x as i32, reach as i32 - y as i32);
            let v = kernel
                .iter()
                .find(|k| (k.0, k.1) == (dx, dy))
                .map_or(0.0, |k| k.2 / peak);
            [v; 4]
        })
    }) {
        log::warn!("could not write {name}: {e}");
    }
    // 밝은 부분을 키운 빛이 1을 넘지 않게 [`HEADROOM`]으로 나눠 둔다.
    let boost = fx.real(3) / 100.0 * 6.0;
    let p = label();
    if boost > 0.0 {
        let s = format!(
            "clip((val/{TOP}-{0})/{1},0,1)",
            num(fx.real(4) / 100.0),
            num((1.0 - fx.real(4) / 100.0).max(1e-6))
        );
        chain += &format!(
            ",split=2[{p}p][{p}q];[{p}q]setparams=alpha_mode=premultiplied,unpremultiply=inplace=1,\
             lutrgb=r='{ENCODE}':g='{ENCODE}':b='{ENCODE}',{},lutrgb=r='{e}':g='{e}':b='{e}'[{p}k];\
             [{p}p][{p}k]blend=c0_mode=multiply:c1_mode=multiply:c2_mode=multiply:c3_mode=normal",
            super::LUMA,
            e = format!("65535*(1+{}*{s}*{s}*(3-2*{s}))/{}", num(boost), num(HEADROOM))
        );
    } else {
        let k = 1.0 / HEADROOM;
        chain += &format!(
            ",{}",
            matrix([
                [k, 0.0, 0.0, 0.0],
                [0.0, k, 0.0, 0.0],
                [0.0, 0.0, k, 0.0],
                [0.0, 0.0, 0.0, 1.0]
            ])
        );
    }
    let (pw, ph) = (w + 2 * reach, h + 2 * reach);
    let g = format!("min(val*{},65535)", num(HEADROOM));
    chain += &format!(
        ",pad={pw}:{ph}:{reach}:{reach},fillborders=left={reach}:right={reach}:top={reach}:bottom={reach}:mode=smear[{p}i];\
         movie=filename={name},format=gbrap16le,pad={pw}:{ph}:{}:{}:color=black@0[{p}c];\
         [{p}i][{p}c]convolve=planes=15:impulse=first,crop={w}:{h}:{reach}:{reach},lutrgb=r='{g}':g='{g}':b='{g}'",
        pw / 2 - reach,
        ph / 2 - reach
    );
    if down > 1.0 {
        chain += &format!(",scale={}:{}:flags=bilinear", size.0, size.1);
    }
    Some(format!("{chain},{}", straight()))
}

/// FilmCraft `poly_radius`: 외접원 반지름 1인 정`n`각형(`rot`만큼 돌린 것)의 `theta` 방향 반지름(`n` = 0은 원).
fn poly_radius(n: u32, theta: f32, rot: f32) -> f32 {
    if n == 0 {
        return 1.0;
    }
    let seg = TAU / n as f32;
    let a = (theta - rot).rem_euclid(seg) - seg / 2.0;
    (std::f32::consts::PI / n as f32).cos() / a.cos()
}

/// FilmCraft `bokeh_kernel`: 고리 `rings`개(반지름 `rr`까지) 위의 탭을 쌍선형 무게로 정수 자리에 모은 커널((dx, dy,
/// 무게), 무게의 합은 1).
fn bokeh_kernel(sides: u32, rot: f32, rr: f32, rings: u32) -> Vec<(i32, i32, f32)> {
    let rings = rings.min(12) as usize;
    let mut taps: Vec<(f32, f32)> = vec![(0.0, 0.0)];
    for ring in 1..=rings {
        let rad = rr * ring as f32 / rings as f32;
        let n = (ring * 8).max(6);
        for i in 0..n {
            let th = TAU * (i as f32 + 0.5 * (ring % 2) as f32) / n as f32;
            let pr = rad * poly_radius(sides, th, rot);
            taps.push((th.cos() * pr, th.sin() * pr));
        }
    }
    let inv = 1.0 / taps.len() as f32;
    let mut kernel: Vec<(i32, i32, f32)> = Vec::new();
    for (dx, dy) in taps {
        let (dx, dy) = if dx.is_finite() && dy.is_finite() {
            (dx, dy)
        } else {
            (0.0, 0.0)
        };
        let (fx, fy) = (dx.floor(), dy.floor());
        let (tx, ty) = (dx - fx, dy - fy);
        let (x0, y0) = (fx as i32, fy as i32);
        for (x, y, w) in [
            (x0, y0, (1.0 - tx) * (1.0 - ty)),
            (x0 + 1, y0, tx * (1.0 - ty)),
            (x0, y0 + 1, (1.0 - tx) * ty),
            (x0 + 1, y0 + 1, tx * ty),
        ] {
            match kernel.iter_mut().find(|k| (k.0, k.1) == (x, y)) {
                Some(k) => k.2 += w * inv,
                None => kernel.push((x, y, w * inv)),
            }
        }
    }
    kernel.retain(|k| k.2 != 0.0);
    kernel
}

/// FilmCraft `fbm`: 옥타브 `octaves`(소수면 마지막 옥타브를 그만큼)의 노이즈 합, 약 −1–1.
fn fbm(x: f32, y: f32, z: f32, octaves: f32, seed: u64) -> f32 {
    let n = octaves.clamp(1.0, 10.0);
    let (mut sum, mut amp, mut freq, mut norm) = (0.0, 1.0, 1.0, 0.0);
    let mut i = 0;
    while (i as f32) < n {
        let k = (n - i as f32).min(1.0);
        sum += noise3(
            x * freq,
            y * freq,
            z * freq + i as f32 * 17.13,
            seed.wrapping_add(i as u64),
        ) * amp
            * k;
        norm += amp * k;
        amp *= 0.5;
        freq *= 2.0;
        i += 1;
    }
    sum / f32::max(norm, 1e-6)
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 라이트 릭(FilmCraft `light_leaks`): 들어오는 가장자리 쪽으로 짙은, 흐르는 노이즈의 색 빛(색상 1과 2 사이)을
/// 스크린·추가·오버레이로 섞는다. 빛은 클립 시간 × 속도로 움직여 장마다 그린다: 빛이 부드러워 작게(가장 잔 무늬가
/// 16픽셀쯤 되게) 그려 늘린다. 그림은 클립 프레임 번호로 이름을 붙여 읽는 곳이 달라도 다시 쓴다(역방향은 읽을 때의
/// 차례로).
fn light_leaks(fx: &Fx, size: (u32, u32), clock: &Clock) -> Option<String> {
    let intensity = fx.real(2) as f32 / 100.0;
    if intensity <= 0.0 || clock.frames <= 0 {
        return None;
    }
    let (w, h) = (size.0 as f32, size.1 as f32);
    let scale = (fx.real(3) as f32 / 100.0).max(0.05) * w.max(h) * 0.6;
    let dir = (fx.real(4) as f32).to_radians();
    let (dx, dy) = (dir.cos(), dir.sin());
    let speed = fx.real(5) as f32;
    let seed = fx.real(6).max(0.0) as u64;
    let mode = fx.value(7);
    let colors = [fx.value(0), fx.value(1)].map(|c| linear_color(c).map(|v| v as f32));
    // 오버레이의 목표(아래)는 1을 넘을 수 있어 `span`으로 나눠 담는다.
    let span = (intensity + 0.5).max(1.0);
    let step = (scale / 64.0).floor().clamp(1.0, 8.0) as u32;
    let (lw, lh) = (size.0.div_ceil(step).max(1), size.1.div_ceil(step).max(1));
    let key = hash_of((VERSION, values(fx), size, clock.rate.num(), clock.rate.den()));
    // 파일 번호는 클립 시간이다. 거꾸로 재생하거나 클립 앞(전환의 핸들)부터 읽으면 0부터 센다(FFmpeg의 `%06d`는
    // 음수에 자리를 하나 더 쓰므로 음수 번호는 쓰지 않는다).
    let (key, start) = if clock.reverse || clock.first < 0 {
        (hash_of((key, clock.reverse, clock.first)), 0)
    } else {
        (key, clock.first)
    };
    let prefix = format!("{}leak-{key:016x}-", crate::hdr::FX_PREFIX);
    let draw = move |t: f32| {
        let rgba = par_rows(lw as usize, lh as usize, 4, |y, line| {
            for (x, px) in line.chunks_mut(4).enumerate() {
                // 작은 그림의 픽셀 중심이 늘린 그림에서 놓이는 자리.
                let (x, y) = ((x as f32 + 0.5) * w / lw as f32, (y as f32 + 0.5) * h / lh as f32);
                let (u, v) = (x / scale, y / scale);
                let along = ((x / w - 0.5) * dx + (y / h - 0.5) * dy) * 2.0;
                let bias = smoothstep(-0.2, 1.0, -along);
                let n = fbm(u + dx * t * 0.3, v + dy * t * 0.3, t * 0.15, 3.0, seed) * 0.5 + 0.5;
                let m = fbm(u * 0.7 + 5.2, v * 0.7, t * 0.1 + 9.0, 2.0, seed) * 0.5 + 0.5;
                let k = smoothstep(0.35, 0.85, n) * bias * intensity;
                let light = [0, 1, 2].map(|i| (colors[0][i] + (colors[1][i] - colors[0][i]) * m) * k);
                // 오버레이는 목표 그림 × (1 − k) + (빛 + ½)·k의 뒷부분을 담는다(k는 1까지).
                let light = if mode == 2 {
                    light.map(|l| (l + 0.5) * k.min(1.0) / span)
                } else {
                    light
                };
                for i in 0..3 {
                    px[i] = (linear_to_srgb(light[i].clamp(0.0, 1.0)) * 255.0).round() as u8;
                }
                px[3] = (k.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        });
        crate::graphic::qoi(lw, lh, &rgba)
    };
    // 한 장을 그리는 일이 줄마다 스레드를 쓴다.
    let frames = {
        let (prefix, clock) = (prefix.clone(), clock.clone());
        move |k: i64| {
            let t = clock.seconds(k) as f32 * speed;
            crate::hdr::write_lut(&format!("{prefix}{:06}.qoi", start + k), || draw(t))
        }
    };
    if let Err(e) = crate::drawn::sequence(clock.frames, true, frames) {
        log::warn!("could not draw the light leaks: {e}");
        return None;
    }
    let p = label();
    let source = format!(
        "{},format=gbrap16le,scale={}:{}:flags=bilinear,{TO_LINEAR16},{}",
        numbered(&prefix, start, clock),
        size.0,
        size.1,
        grid_pts(clock)
    );
    let sync = "ts_sync_mode=nearest";
    let mix = match mode {
        // 추가: 색에 더하고 투명도는 스크린.
        1 => format!(
            "{source}[{p}l];[{p}b][{p}l]blend=c0_mode=addition:c1_mode=addition:c2_mode=addition:c3_mode=screen:{sync}"
        ),
        // 오버레이: 목표 t = 그림 × (1 − k) + (빛 + ½)·k를 `span`으로 나눠 만들고, 그림이 ½ 아래면 2 × 그림 × t,
        // 위면 1 − 2(1 − 그림)(1 − t)(t는 1까지)로 섞는다(FilmCraft `blend_simple(4, …)`). 투명도는 스크린.
        2 => {
            let e = format!(
                "if(lt(A,32768),min(2*A*B*{0}/65535,65535),max(65535-2*(65535-A)*max(65535-B*{0},0)/65535,0))",
                num(f64::from(span))
            );
            let d = format!("val/{}", num(f64::from(span)));
            format!(
                "{source},split=2[{p}l1][{p}l2];[{p}l1]colorchannelmixer=rr=0:gg=0:bb=0:ra=1:ga=1:ba=1[{p}q];\
                 [{p}b]split=3[{p}b1][{p}b2][{p}b3];\
                 [{p}b1][{p}q]blend=c0_mode=multiply:c1_mode=multiply:c2_mode=multiply:c3_mode=normal:{sync}[{p}m];\
                 [{p}b2][{p}m]blend=c0_mode=subtract:c1_mode=subtract:c2_mode=subtract:c3_mode=normal:{sync},\
                 lutrgb=r='{d}':g='{d}':b='{d}'[{p}d];\
                 [{p}d][{p}l2]blend=c0_mode=addition:c1_mode=addition:c2_mode=addition:c3_opacity=0:{sync}[{p}t];\
                 [{p}b3][{p}t]blend=c0_expr='{e}':c1_expr='{e}':c2_expr='{e}':c3_mode=screen:{sync}"
            )
        }
        // 스크린.
        _ => format!("{source}[{p}l];[{p}b][{p}l]blend=all_mode=screen:{sync}"),
    };
    Some(format!("format=gbrap16le,{TO_LINEAR16}[{p}b];{mix},{FROM_LINEAR16}"))
}

/// 번호를 붙인 그림들 `{prefix}000000.qoi`…(`start`번부터)을 차례로 읽는 원본.
pub(super) fn numbered(prefix: &str, start: i64, clock: &Clock) -> String {
    let (num, den) = clock.fps;
    format!("movie=filename={prefix}%06d.qoi:f=image2:format_opts='start_number={start}\\:framerate={num}/{den}'")
}

/// [`numbered`]의 k번째 장을 효과가 받는 격자(`fps`)의 k번째 장과 같은 시각에 둔다.
pub(super) fn grid_pts(clock: &Clock) -> String {
    let (num, den) = clock.fps;
    let first_pts = (clock.start.parse::<f64>().unwrap_or(0.0) * 1e6).trunc() * num as f64 / den as f64 / 1e6;
    format!("setpts=({}+N)*{den}/{num}/TB", first_pts.round() as i64)
}

/// 조명 효과의 조명 하나.
struct Lamp {
    kind: i32,
    color: [f32; 3],
    centre: (f64, f64),
    major: f64,
    minor: f64,
    /// 각도의 (sin, cos).
    rot: (f64, f64),
    intensity: f32,
    focus: f32,
}

/// 조명 효과(FilmCraft `lighting`): 앰비언스와 조명 다섯(방향성·무지향·스포트라이트)의 빛을 곧은 색에 곱하고, 표면
/// 광택의 반사광(재질만큼 원래 색을 띤다)을 더해 노출을 곱한다. 돌출 높이가 있으면 휘도의 기울기로 빛을 기울인다.
///
/// 돌출이 없고 빛이 음수가 아니면 빛(곱할 것)과 반사광(더할 것)은 픽셀 자리만의 값이라 16비트 그림 둘로 한 번
/// 굽는다. 아니면 `geq`로 픽셀마다 계산한다(느리다).
fn lighting(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let (w, h) = (f64::from(size.0), f64::from(size.1));
    let diag = w.hypot(h);
    let lamps: Vec<Lamp> = (0..LIGHTS)
        .map(|l| l * LIGHT_PARAMS)
        .map(|b| Lamp {
            kind: fx.value(b),
            color: linear_color(fx.value(b + 1)).map(|v| v as f32),
            centre: (fx.real(b + 2) / 100.0 * w, fx.real(b + 3) / 100.0 * h),
            major: (fx.real(b + 4) / 100.0 * diag).max(1.0),
            minor: (fx.real(b + 5) / 100.0 * diag).max(1.0),
            rot: fx.real(b + 6).to_radians().sin_cos(),
            intensity: fx.real(b + 7) as f32 / 20.0,
            focus: fx.real(b + 8) as f32 / 100.0,
        })
        .filter(|l| l.kind != 0)
        .collect();
    let s = LIGHTS * LIGHT_PARAMS;
    let ambient = linear_color(fx.value(s)).map(|v| (v * fx.real(s + 1) / 100.0) as f32);
    let gloss = fx.real(s + 2) as f32 / 100.0;
    let material = (fx.real(s + 3) as f32 / 100.0 + 1.0) / 2.0;
    let exposure = 2f32.powf(fx.real(s + 4) as f32 / 100.0 * 2.0);
    let bump = fx.real(s + 5) as f32 / 100.0 * 4.0;
    let white_high = fx.value(s + 6) == 1;
    let falloff = |l: &Lamp, px: f64, py: f64| -> f32 {
        let (dx, dy) = (px - l.centre.0, py - l.centre.1);
        let (sn, cs) = l.rot;
        match l.kind {
            1 => 1.0,
            2 => (1.0 - ((dx * dx + dy * dy).sqrt() / l.major) as f32).max(0.0).powi(2),
            _ => {
                let (u, v) = (dx * cs + dy * sn, -dx * sn + dy * cs);
                let d = ((u / l.major).powi(2) + (v / l.minor).powi(2)).sqrt() as f32;
                1.0 - smoothstep(l.focus * 0.95, 1.0, d)
            }
        }
    };
    if bump == 0.0 && ambient.iter().all(|v| *v >= 0.0) && lamps.iter().all(|l| l.intensity >= 0.0) {
        // 결과 = 색 × 빛 + 반사광 × (1 − 재질), 빛 = (앰비언스 + Σ조명 + 반사광 × 재질) × 노출.
        let maps = |px: f64, py: f64| {
            let mut light = ambient;
            let mut spec = [0.0f32; 3];
            for l in &lamps {
                let fall = falloff(l, px, py);
                for k in 0..3 {
                    light[k] += l.color[k] * l.intensity * fall;
                    spec[k] += l.color[k] * gloss.max(0.0) * fall.powi(8) * l.intensity.max(0.0);
                }
            }
            let times = [0, 1, 2].map(|k| (light[k] + spec[k] * material) * exposure);
            let plus = spec.map(|v| v * (1.0 - material) * exposure);
            (times, plus)
        };
        let mut peak = 0.0f32;
        for y in 0..size.1 {
            for x in 0..size.0 {
                let (times, _) = maps(f64::from(x) + 0.5, f64::from(y) + 0.5);
                peak = times.iter().copied().fold(peak, f32::max);
            }
        }
        let peak = peak.max(1e-6);
        let key = hash_of((VERSION, values(fx), size));
        let names = ["times", "plus"].map(|n| format!("{}light-{n}-{key:016x}.pam", crate::hdr::FX_PREFIX));
        for (i, name) in names.iter().enumerate() {
            if let Err(e) = crate::hdr::write_lut(name, || {
                pam(size, |x, y| {
                    let (times, plus) = maps(x, y);
                    let v = if i == 0 { times.map(|t| t / peak) } else { plus };
                    [v[0], v[1], v[2], 1.0]
                })
            }) {
                log::warn!("could not write {name}: {e}");
            }
        }
        let p = label();
        let g = format!("min(val*{},65535)", num(f64::from(peak)));
        return Some(format!(
            "format=gbrap16le,{TO_LINEAR16}[{p}c];movie=filename={},format=gbrap16le[{p}t];movie=filename={},format=gbrap16le[{p}s];\
             [{p}c][{p}t]blend=c0_mode=multiply:c1_mode=multiply:c2_mode=multiply:c3_mode=normal,\
             lutrgb=r='{g}':g='{g}':b='{g}'[{p}m];[{p}m][{p}s]blend=c0_mode=addition:c1_mode=addition:c2_mode=addition:c3_mode=normal,\
             {FROM_LINEAR16}",
            names[0], names[1]
        ));
    }
    // 픽셀마다: 휘도 기울기(가장자리 반복), 조명마다 감쇠·기울임, 빛과 반사광.
    let lum = |x: &str, y: &str| {
        let l = format!("(0.2126*r({x},{y})+0.7152*g({x},{y})+0.0722*b({x},{y}))/65535");
        if white_high { l } else { format!("(1-{l})") }
    };
    let mut pre = String::new();
    if bump != 0.0 {
        // st(0) = gx, st(1) = gy
        pre += &format!(
            "st(0,({}-{})*{b});st(1,({}-{})*{b});",
            lum("X+1", "Y"),
            lum("X-1", "Y"),
            lum("X", "Y+1"),
            lum("X", "Y-1"),
            b = num(f64::from(bump))
        );
    }
    let channel = |k: usize| {
        // st(2) = 빛, st(3) = 반사광, st(4) = 감쇠, st(5) = 기울임, st(6)·st(7) = 조명까지(또는 방향).
        let mut e = format!("{pre}st(2,{});st(3,0);", num(f64::from(ambient[k])));
        for l in &lamps {
            let (cx, cy) = (num(l.centre.0), num(l.centre.1));
            let (sn, cs) = (num(l.rot.0), num(l.rot.1));
            let (dx, dy) = (format!("(X+0.5-{cx})"), format!("(Y+0.5-{cy})"));
            let fall = match l.kind {
                1 => "1".to_string(),
                2 => format!("pow(max(1-hypot({dx},{dy})/{},0),2)", num(l.major)),
                _ => {
                    let u = format!("({dx}*{cs}+{dy}*{sn})");
                    let v = format!("(-{dx}*{sn}+{dy}*{cs})");
                    let e0 = num(f64::from(l.focus * 0.95));
                    let t = format!(
                        "clip((hypot({u}/{},{v}/{})-{e0})/max(1-{e0},0.000001),0,1)",
                        num(l.major),
                        num(l.minor)
                    );
                    format!("(1-{t}*{t}*(3-2*{t}))")
                }
            };
            e += &format!("st(4,{fall});");
            let shade = if bump != 0.0 {
                let (lx, ly) = if l.kind == 1 {
                    (cs.clone(), sn.clone())
                } else {
                    (format!("(-{dx})"), format!("(-{dy})"))
                };
                format!(
                    "st(6,{lx});st(7,{ly});st(5,max(1-(ld(0)*ld(6)+ld(1)*ld(7))/max(hypot(ld(6),ld(7)),0.000001),0));"
                )
            } else {
                "st(5,1);".into()
            };
            e += &shade;
            e += &format!(
                "st(2,ld(2)+{}*ld(4)*ld(5));st(3,ld(3)+{}*pow(ld(4),8));",
                num(f64::from(l.color[k] * l.intensity)),
                num(f64::from(l.color[k] * gloss.max(0.0) * l.intensity.max(0.0)))
            );
        }
        let c = format!("{}(X,Y)/65535", ["r", "g", "b"][k]);
        format!(
            "{e}65535*clip(({c}*ld(2)+ld(3)*{}+ld(3)*{c}*{})*{},0,1)",
            num(f64::from(1.0 - material)),
            num(f64::from(material)),
            num(f64::from(exposure))
        )
    };
    Some(format!(
        "format=gbrap16le,{TO_LINEAR16},geq=r='{}':g='{}':b='{}':a='alpha(X,Y)',{FROM_LINEAR16}",
        channel(0),
        channel(1),
        channel(2)
    ))
}
