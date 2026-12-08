//! 혼합 모드(FilmCraft `crates/render/src/blend.rs`)를 FFmpeg 필터로: 층(스트레이트 알파, 불투명도는 알파에
//! 담겨 있다)을 아래 그림에 모드대로 얹는다. 식은 W3C Compositing and Blending과 같다(b는 아래, s는 층, 0–1).
//!
//! FilmCraft는 보통을 선형 빛에서, 나머지 모드는 화면 부호화 값(파일의 R'G'B')에서 계산한다. 여기서는 모두 감마
//! 부호화 값에서 섞는다(Katarina의 `overlay`와 같은, 이미 있는 차이).
//!
//! - **분리 모드 19개**: 채널마다 `lut2`로 FilmCraft의 식을 그대로 계산한다(8비트의 모든 짝에서 1단계 안).
//! - **디졸브**: 출력 픽셀 자리의 고정 무늬(`hash2`)를 알파에 담은 그림과 층의 알파를 견줘 그 픽셀을 그리거나
//!   버린다(FilmCraft와 같은 확률, 시간에 따라 바뀌지 않고 출력 크기에 따라 바뀐다).
//! - **더 어두운 색상·더 밝은 색상**: 두 그림의 휘도(FilmCraft의 0.3·0.59·0.11)를 10비트로 견줘 고른다.
//! - **색상·광도**: BT.601 전체 범위 16비트 YCbCr에서 한쪽의 Y와 다른 쪽의 Cb·Cr을 합쳐 큐브(YCbCr → RGB와
//!   FilmCraft의 ClipColor)로 바꾼다.
//! - **색조·채도**: 10비트 색차의 각도와 크기(Sat)를 `lut2`로 구해 아래의 Y와 함께 큐브(색차 = 크기·방향 → RGB,
//!   ClipColor)로 바꾼다. 색조는 방향을 층에서, 크기를 아래에서 가져오고 채도는 반대다. 방향 쪽이 회색이면 크기를
//!   0으로 한다(FilmCraft의 SetSat이 회색을 0으로 하는 것과 같다).
//!
//! 섞은 색 `M = B(아래, 층)`을 구한 뒤, 아래가 투명할 수 있으면 `X = 층·(1 − 아래 알파) + M·아래 알파`로 아래가
//! 있는 만큼만 섞고 층의 알파로 얹는다. 스트레이트 알파의 `overlay`로 FilmCraft의
//! `sp·(1 − da) + d·(1 − sa) + sa·da·M`과 같아서, 아무것도 없는 곳(투명한 바탕)에서는 보통과 같다.

use std::f64::consts::PI;
use std::fmt::Write as _;
use std::io;

/// 혼합 모드(FilmCraft·프리미어의 27개, 메뉴 순서).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Blend {
    #[default]
    Normal,
    Dissolve,
    Darken,
    Multiply,
    ColorBurn,
    LinearBurn,
    DarkerColor,
    Lighten,
    Screen,
    ColorDodge,
    LinearDodge,
    LighterColor,
    Overlay,
    SoftLight,
    HardLight,
    VividLight,
    LinearLight,
    PinLight,
    HardMix,
    Difference,
    Exclusion,
    Subtract,
    Divide,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl Blend {
    /// 메뉴 순서.
    pub const ALL: [Blend; 27] = [
        Blend::Normal,
        Blend::Dissolve,
        Blend::Darken,
        Blend::Multiply,
        Blend::ColorBurn,
        Blend::LinearBurn,
        Blend::DarkerColor,
        Blend::Lighten,
        Blend::Screen,
        Blend::ColorDodge,
        Blend::LinearDodge,
        Blend::LighterColor,
        Blend::Overlay,
        Blend::SoftLight,
        Blend::HardLight,
        Blend::VividLight,
        Blend::LinearLight,
        Blend::PinLight,
        Blend::HardMix,
        Blend::Difference,
        Blend::Exclusion,
        Blend::Subtract,
        Blend::Divide,
        Blend::Hue,
        Blend::Saturation,
        Blend::Color,
        Blend::Luminosity,
    ];
}

/// 큐브와 무늬 파일의 판(계산이 바뀌면 올린다).
const VERSION: u32 = 1;
/// 색상·광도 큐브(Cr, Y, Cb → RGB) 이름.
const YCC_CUBE: &str = "blend-ycc-v1.cube";
/// 색조·채도 큐브(크기, Y, 각도 → RGB) 이름.
const HUE_CUBE: &str = "blend-hue-v1.cube";
/// 큐브 한 변의 격자 수.
const CUBE_SIZE: usize = 65;
/// BT.601 전체 범위 YCbCr → RGB의 색차 계수: R = Y + 1.402·Cr, G = Y − 0.344136·Cb − 0.714136·Cr, B = Y + 1.772·Cb.
const CR_R: f64 = 1.402;
const CB_G: f64 = 0.344_136;
const CR_G: f64 = 0.714_136;
const CB_B: f64 = 1.772;
/// FFmpeg(swscale)이 회색에 주는 16비트·10비트 색차 값.
const CHROMA_ZERO_16: f64 = 32768.0;
const CHROMA_ZERO_10: f64 = 511.0;

/// 디졸브 무늬 파일 이름(출력 크기마다 하나).
pub fn dissolve_name(size: (u32, u32)) -> String {
    format!("dissolve-{}x{}-v{VERSION}.qoi", size.0, size.1)
}

/// 출력 픽셀 (x, y)의 고정 난수(0–1, 24비트). FilmCraft와 같은 섞기다.
fn hash2(x: u64, y: u64) -> u64 {
    let mut h = x.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ y.wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    h ^= h >> 31;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 29;
    h >> 40
}

/// 디졸브 무늬: 알파에 `floor(hash2 · 255)`. 층의 알파 a(8비트)와 견주면 `a > 무늬`일 확률이 a/255다.
fn dissolve_pattern(size: (u32, u32)) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(size.0 as usize * size.1 as usize * 4);
    for y in 0..u64::from(size.1) {
        for x in 0..u64::from(size.0) {
            rgba.extend_from_slice(&[255, 255, 255, ((hash2(x, y) * 255) >> 24) as u8]);
        }
    }
    rgba
}

/// FilmCraft의 휘도.
fn lum(c: [f64; 3]) -> f64 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

/// 색역 밖의 색을 휘도 쪽으로 당겨 넣는다(FilmCraft의 ClipColor, W3C).
fn clip_color(c: [f64; 3]) -> [f64; 3] {
    let l = lum(c);
    let n = c[0].min(c[1]).min(c[2]);
    let x = c[0].max(c[1]).max(c[2]);
    let mut o = c;
    if n < 0.0 {
        o = o.map(|v| l + (v - l) * l / (l - n).max(1e-6));
    }
    if x > 1.0 {
        o = o.map(|v| l + (v - l) * (1.0 - l) / (x - l).max(1e-6));
    }
    o.map(|v| v.clamp(0.0, 1.0))
}

/// BT.601 색차 (cb, cr)의 RGB 성분(Y = 0).
fn chroma_rgb(cb: f64, cr: f64) -> [f64; 3] {
    [CR_R * cr, -CB_G * cb - CR_G * cr, CB_B * cb]
}

/// `.cube` 3D LUT: 격자점 (r, g, b)(0–1, 빨강이 가장 빨리 바뀐다)마다 `f`의 RGB.
fn cube(title: &str, f: impl Fn(f64, f64, f64) -> [f64; 3]) -> String {
    let n = CUBE_SIZE;
    let mut text = format!("TITLE \"{title}\"\nLUT_3D_SIZE {n}\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1\n");
    let step = |i: usize| i as f64 / (n - 1) as f64;
    for b in 0..n {
        for g in 0..n {
            for r in 0..n {
                let [r, g, b] = f(step(r), step(g), step(b));
                let _ = writeln!(text, "{r:.6} {g:.6} {b:.6}");
            }
        }
    }
    text
}

/// 색상·광도 큐브: (R = Cr, G = Y, B = Cb, 16비트 전체 범위) → RGB → ClipColor.
fn ycc_cube() -> String {
    let zero = CHROMA_ZERO_16 / 65535.0;
    cube("Katarina YCbCr to RGB", |cr, y, cb| {
        let c = chroma_rgb(cb - zero, cr - zero);
        clip_color(c.map(|v| y + v))
    })
}

/// 색조·채도 큐브: (R = 크기/2, G = Y, B = 각도/2π) → Y + 크기·방향/Sat(방향) → ClipColor.
fn hue_cube() -> String {
    cube("Katarina hue and saturation", |half_sat, y, turn| {
        let (sin, cos) = (turn * 2.0 * PI).sin_cos();
        let u = chroma_rgb(cos, sin);
        let sat = u.iter().fold(f64::NEG_INFINITY, |a, v| a.max(*v)) - u.iter().fold(f64::INFINITY, |a, v| a.min(*v));
        clip_color(u.map(|v| y + 2.0 * half_sat * v / sat))
    })
}

/// `mode`가 읽는 파일(디졸브 무늬는 출력 크기 `size`마다)을 LUT 폴더에 써 둔다. 이미 있으면 그대로 둔다.
pub fn prepare(mode: Blend, size: (u32, u32)) -> io::Result<()> {
    match mode {
        Blend::Dissolve => crate::hdr::write_lut(&dissolve_name(size), || {
            crate::graphic::qoi(size.0, size.1, &dissolve_pattern(size))
        }),
        Blend::Color | Blend::Luminosity => crate::hdr::write_lut(YCC_CUBE, ycc_cube),
        Blend::Hue | Blend::Saturation => crate::hdr::write_lut(HUE_CUBE, hue_cube),
        _ => Ok(()),
    }
}

fn screen(b: &str, s: &str) -> String {
    format!("({b})+({s})-({b})*({s})")
}

fn burn(b: &str, s: &str) -> String {
    format!("if(gte({b},1),1,if(lte({s},0),0,1-min(1,(1-({b}))/({s}))))")
}

fn dodge(b: &str, s: &str) -> String {
    format!("if(lte({b},0),0,if(gte({s},1),1,min(1,({b})/(1-({s})))))")
}

fn hard_light(b: &str, s: &str) -> String {
    format!("if(lte({s},0.5),2*({b})*({s}),{})", screen(b, &format!("2*({s})-1")))
}

fn vivid_light(b: &str, s: &str) -> String {
    format!(
        "if(lte({s},0.5),{},{})",
        burn(b, &format!("2*({s})")),
        dodge(b, &format!("2*({s})-1"))
    )
}

/// 분리 모드의 식 B(b, s)(0–1). 분리 모드가 아니면 `None`.
fn separable(mode: Blend) -> Option<String> {
    let (s, b) = ("ld(0)", "ld(1)");
    Some(match mode {
        Blend::Darken => format!("min({b},{s})"),
        Blend::Multiply => format!("{b}*{s}"),
        Blend::ColorBurn => burn(b, s),
        Blend::LinearBurn => format!("max(0,{b}+{s}-1)"),
        Blend::Lighten => format!("max({b},{s})"),
        Blend::Screen => screen(b, s),
        Blend::ColorDodge => dodge(b, s),
        Blend::LinearDodge => format!("min(1,{b}+{s})"),
        Blend::Overlay => hard_light(s, b),
        Blend::SoftLight => format!(
            "if(lte({s},0.5),{b}-(1-2*{s})*{b}*(1-{b}),{b}+(2*{s}-1)*(if(lte({b},0.25),((16*{b}-12)*{b}+4)*{b},sqrt({b}))-{b}))"
        ),
        Blend::HardLight => hard_light(b, s),
        Blend::VividLight => vivid_light(b, s),
        Blend::LinearLight => format!("{b}+2*{s}-1"),
        Blend::PinLight => format!("if(lte({s},0.5),min({b},2*{s}),max({b},2*{s}-1))"),
        Blend::HardMix => format!("gte({},0.5)", vivid_light(b, s)),
        Blend::Difference => format!("abs({b}-{s})"),
        Blend::Exclusion => format!("{b}+{s}-2*{b}*{s}"),
        Blend::Subtract => format!("max(0,{b}-{s})"),
        Blend::Divide => format!("if(lte({s},0),1,min(1,{b}/{s}))"),
        _ => return None,
    })
}

/// 회색 → 0인 10비트 색차의 정규화: `ld(0)` = cb, `ld(1)` = cr(x = Cb, y = Cr).
fn chroma10() -> String {
    format!("st(0,(x-{CHROMA_ZERO_10})/1023);st(1,(y-{CHROMA_ZERO_10})/1023);")
}

/// 10비트 색차의 Sat(RGB 성분의 가장 큰 것 − 가장 작은 것)를 `ld(5)`에 둔다.
fn sat10() -> String {
    format!(
        "{}st(2,{CR_R}*ld(1));st(3,-{CB_G}*ld(0)-{CR_G}*ld(1));st(4,{CB_B}*ld(0));\
         st(5,max(ld(2),max(ld(3),ld(4)))-min(ld(2),min(ld(3),ld(4))));",
        chroma10()
    )
}

/// RGB를 BT.601 전체 범위 YCbCr(`format`)로.
fn to_ycc(format: &str) -> String {
    format!("scale=out_color_matrix=bt601:out_range=full,format={format}")
}

/// 층 `{t}ls`와 아래 `{t}db`(둘 다 gbrp)를 섞은 색(gbrp)을 `{t}m`으로 내는 필터 문들(보통·디졸브가 아닌 모드).
fn blended(mode: Blend, t: &str) -> String {
    let (s, b, m) = (format!("{t}ls"), format!("{t}db"), format!("{t}m"));
    if let Some(e) = separable(mode) {
        // lut2는 [층][아래]: x = 층, y = 아래. 값을 버리므로 반올림하려고 0.5를 더한다.
        let e = format!("st(0,x/255);st(1,y/255);clip({e},0,1)*255+0.5");
        return format!("[{s}][{b}]lut2=c0='{e}':c1='{e}':c2='{e}'[{m}]");
    }
    match mode {
        Blend::DarkerColor | Blend::LighterColor => {
            let pick = if mode == Blend::DarkerColor { "lt" } else { "gt" };
            let luma = "format=gbrp10le,colorchannelmixer=rr=0.3:rg=0.59:rb=0.11:gr=0.3:gg=0.59:gb=0.11:br=0.3:bg=0.59:bb=0.11";
            let k = format!("255*{pick}(x,y)");
            format!(
                "[{s}]split[{t}s0][{t}s1];[{b}]split[{t}b0][{t}b1];[{t}s0]{luma}[{t}sy];[{t}b0]{luma}[{t}by];\
                 [{t}sy][{t}by]lut2=d=8:c0='{k}':c1='{k}':c2='{k}',format=gbrp[{t}k];\
                 [{t}b1][{t}s1][{t}k]maskedmerge[{m}]"
            )
        }
        Blend::Color | Blend::Luminosity => {
            // Y는 첫 입력에서, Cb·Cr은 둘째 입력에서: 색상은 [아래][층], 광도는 [층][아래].
            let (first, second) = if mode == Blend::Color {
                (format!("{t}by"), format!("{t}sy"))
            } else {
                (format!("{t}sy"), format!("{t}by"))
            };
            let ycc = to_ycc("yuv444p16le");
            format!(
                "[{s}]{ycc}[{t}sy];[{b}]{ycc}[{t}by];[{first}][{second}]\
                 mergeplanes=map0s=0:map0p=0:map1s=1:map1p=1:map2s=1:map2p=2:format=gbrp16le,\
                 lut3d=file={YCC_CUBE}:interp=tetrahedral,format=gbrp[{m}]"
            )
        }
        Blend::Hue | Blend::Saturation => {
            // 방향(각도와 회색인지)은 색조면 층, 채도면 아래에서. 크기는 다른 쪽에서.
            let (dir, size) = if mode == Blend::Hue { ("s", "b") } else { ("b", "s") };
            let ycc = to_ycc("yuv444p10le");
            let angle = format!("{}65535*mod(atan2(ld(1),ld(0))/(2*PI)+1,1)+0.5", chroma10());
            let live = format!("{}65535*gt(ld(5),0.000001)", sat10());
            let magnitude = format!("{}65535*min(ld(5)/2,1)+0.5", sat10());
            format!(
                "[{s}]{ycc},extractplanes=u+v[{t}su][{t}sv];[{b}]{ycc},extractplanes=y+u+v[{t}by][{t}bu][{t}bv];\
                 [{t}{dir}u]split[{t}du0][{t}du1];[{t}{dir}v]split[{t}dv0][{t}dv1];\
                 [{t}du0][{t}dv0]lut2=d=16:c0='{angle}'[{t}angle];\
                 [{t}du1][{t}dv1]lut2=d=16:c0='{live}'[{t}live];\
                 [{t}{size}u][{t}{size}v]lut2=d=16:c0='{magnitude}',split[{t}mag0][{t}mag1];\
                 [{t}mag1]lut=c0=0[{t}zero];[{t}zero][{t}mag0][{t}live]maskedmerge[{t}mag];\
                 [{t}by]format=gray16le[{t}y];[{t}y][{t}angle][{t}mag]\
                 mergeplanes=map0s=0:map0p=0:map1s=1:map1p=0:map2s=2:map2p=0:format=gbrp16le,\
                 lut3d=file={HUE_CUBE}:interp=tetrahedral,format=gbrp[{m}]"
            )
        }
        // 분리 모드는 위에서 다뤘고, 보통·디졸브는 섞은 색을 쓰지 않는다.
        _ => unreachable!("{mode:?}"),
    }
}

/// 층 `layer`(스트레이트 알파)를 `below` 위에 `mode`로 얹어 `out`으로 내는 필터 문들(`;`로 잇는다). 안의 라벨은
/// `tag`로 시작한다(그래프에서 하나뿐이어야 한다). `below`가 어디서나 불투명하면 `opaque`(아래 알파를 읽지
/// 않는다). 디졸브·색상·광도·색조·채도는 [`prepare`]가 써 둔 파일을 읽는다(FFmpeg를 LUT 폴더에서 실행한다).
/// 디졸브의 무늬는 출력 크기 `size`의 것이다.
pub fn composite(
    mode: Blend,
    below: &str,
    layer: &str,
    out: &str,
    tag: &str,
    opaque: bool,
    size: (u32, u32),
) -> String {
    let t = tag;
    match mode {
        Blend::Normal => format!("[{below}][{layer}]overlay=format=auto[{out}]"),
        Blend::Dissolve => format!(
            "[{layer}]split[{t}c][{t}a];[{t}a]alphaextract[{t}al];movie=filename={},alphaextract[{t}n];\
             [{t}al][{t}n]lut2=c0='255*gt(x,y)'[{t}k];[{t}c][{t}k]alphamerge[{t}l];\
             [{below}][{t}l]overlay=format=auto[{out}]",
            dissolve_name(size)
        ),
        _ => {
            let mut f = format!("[{below}]split[{t}d0][{t}d1];");
            if opaque {
                let _ = write!(
                    f,
                    "[{t}d0]format=gbrp[{t}db];[{layer}]format=gbrap,split[{t}l0][{t}l1];"
                );
            } else {
                let _ = write!(
                    f,
                    "[{t}d0]format=gbrap,split[{t}dc][{t}dq];[{t}dc]format=gbrp[{t}db];\
                     [{t}dq]alphaextract,format=gbrp[{t}da];[{layer}]format=gbrap,split=3[{t}l0][{t}l1][{t}l2];"
                );
            }
            let _ = write!(f, "[{t}l0]format=gbrp[{t}ls];{};", blended(mode, t));
            let mixed = if opaque {
                format!("{t}m")
            } else {
                // 아래가 있는 만큼만 섞는다: X = 층·(1 − da) + M·da.
                let _ = write!(f, "[{t}l2]format=gbrp[{t}lc];[{t}lc][{t}m][{t}da]maskedmerge[{t}x];");
                format!("{t}x")
            };
            let _ = write!(
                f,
                "[{t}l1]alphaextract[{t}la];[{mixed}][{t}la]alphamerge[{t}xa];[{t}d1][{t}xa]overlay=format=auto[{out}]"
            );
            f
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::process::Stdio;

    /// FilmCraft의 분리 모드 B(b, s).
    fn sep(mode: Blend, b: f64, s: f64) -> f64 {
        match mode {
            Blend::Darken => b.min(s),
            Blend::Multiply => b * s,
            Blend::ColorBurn => {
                if b >= 1.0 {
                    1.0
                } else if s <= 0.0 {
                    0.0
                } else {
                    1.0 - ((1.0 - b) / s).min(1.0)
                }
            }
            Blend::LinearBurn => (b + s - 1.0).max(0.0),
            Blend::Lighten => b.max(s),
            Blend::Screen => b + s - b * s,
            Blend::ColorDodge => {
                if b <= 0.0 {
                    0.0
                } else if s >= 1.0 {
                    1.0
                } else {
                    (b / (1.0 - s)).min(1.0)
                }
            }
            Blend::LinearDodge => (b + s).min(1.0),
            Blend::Overlay => sep(Blend::HardLight, s, b),
            Blend::HardLight => {
                if s <= 0.5 {
                    b * 2.0 * s
                } else {
                    sep(Blend::Screen, b, 2.0 * s - 1.0)
                }
            }
            Blend::SoftLight => {
                if s <= 0.5 {
                    b - (1.0 - 2.0 * s) * b * (1.0 - b)
                } else {
                    let d = if b <= 0.25 {
                        ((16.0 * b - 12.0) * b + 4.0) * b
                    } else {
                        b.sqrt()
                    };
                    b + (2.0 * s - 1.0) * (d - b)
                }
            }
            Blend::VividLight => {
                if s <= 0.5 {
                    sep(Blend::ColorBurn, b, 2.0 * s)
                } else {
                    sep(Blend::ColorDodge, b, 2.0 * s - 1.0)
                }
            }
            Blend::LinearLight => (b + 2.0 * s - 1.0).clamp(0.0, 1.0),
            Blend::PinLight => {
                if s <= 0.5 {
                    b.min(2.0 * s)
                } else {
                    b.max(2.0 * s - 1.0)
                }
            }
            Blend::HardMix => f64::from(u8::from(sep(Blend::VividLight, b, s) >= 0.5)),
            Blend::Difference => (b - s).abs(),
            Blend::Exclusion => b + s - 2.0 * b * s,
            Blend::Subtract => (b - s).max(0.0),
            Blend::Divide => {
                if s <= 0.0 {
                    1.0
                } else {
                    (b / s).min(1.0)
                }
            }
            _ => s,
        }
    }

    fn set_lum(c: [f64; 3], l: f64) -> [f64; 3] {
        let d = l - lum(c);
        clip_color(c.map(|v| v + d))
    }

    fn sat(c: [f64; 3]) -> f64 {
        c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
    }

    fn set_sat(c: [f64; 3], s: f64) -> [f64; 3] {
        let (mx, mn) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
        if mx - mn <= 1e-6 {
            return [0.0; 3];
        }
        c.map(|v| (v - mn) * s / (mx - mn))
    }

    /// FilmCraft의 B(b, s)(세 채널).
    fn blend_rgb(mode: Blend, b: [f64; 3], s: [f64; 3]) -> [f64; 3] {
        match mode {
            Blend::Hue => set_lum(set_sat(s, sat(b)), lum(b)),
            Blend::Saturation => set_lum(set_sat(b, sat(s)), lum(b)),
            Blend::Color => set_lum(s, lum(b)),
            Blend::Luminosity => set_lum(b, lum(s)),
            Blend::DarkerColor => {
                if lum(s) < lum(b) {
                    s
                } else {
                    b
                }
            }
            Blend::LighterColor => {
                if lum(s) > lum(b) {
                    s
                } else {
                    b
                }
            }
            m => [0, 1, 2].map(|k| sep(m, b[k], s[k]).clamp(0.0, 1.0)),
        }
    }

    const W: u32 = 256;
    const H: u32 = 256;

    /// 층과 아래(RGBA, W×H)를 `mode`로 섞은 RGBA(LUT 폴더에서 FFmpeg를 돌린다).
    fn run(mode: Blend, layer: &[[u8; 4]], below: &[[u8; 4]], opaque: bool) -> Vec<[u8; 4]> {
        let base = if opaque { "gbrp" } else { "gbrap" };
        let filter = format!(
            "[0]split[a][b];[a]crop={W}:{H}:0:0,format=gbrap[L];[b]crop={W}:{H}:0:{H},format={base}[D];{}",
            composite(mode, "D", "L", "out", "t", opaque, (W, H))
        );
        std::fs::create_dir_all(crate::hdr::lut_dir()).unwrap();
        let tools = katarina_testkit::tools();
        let mut child = std::process::Command::new(&tools.ffmpeg)
            .current_dir(crate::hdr::lut_dir())
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
            ])
            .args([
                "-s",
                &format!("{W}x{}", 2 * H),
                "-i",
                "pipe:0",
                "-filter_complex",
                &filter,
            ])
            .args([
                "-map",
                "[out]",
                "-frames:v",
                "1",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
                "pipe:1",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let input: Vec<u8> = layer.iter().chain(below).flatten().copied().collect();
        let mut stdin = child.stdin.take().unwrap();
        let writer = std::thread::spawn(move || stdin.write_all(&input));
        let output = child.wait_with_output().unwrap();
        writer.join().unwrap().unwrap();
        assert!(
            output.status.success(),
            "{mode:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout.as_chunks::<4>().0.to_vec()
    }

    /// 정해진 씨앗의 난수 색(xorshift).
    fn random_colours(seed: u64, n: usize) -> Vec<[u8; 4]> {
        let mut x = seed;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let v = x.to_le_bytes();
                [v[0], v[1], v[2], 255]
            })
            .collect()
    }

    /// FilmCraft와의 채널별 오차: (99번째 백분위, 가장 큰 것, 2단계 넘게 다른 픽셀의 비율).
    fn errors(mode: Blend, layer: &[[u8; 4]], below: &[[u8; 4]], out: &[[u8; 4]]) -> (u8, u8, f64) {
        let f = |p: &[u8; 4]| [p[0], p[1], p[2]].map(|v| f64::from(v) / 255.0);
        let mut all = Vec::new();
        let mut off = 0;
        for ((s, b), o) in layer.iter().zip(below).zip(out) {
            let want = blend_rgb(mode, f(b), f(s)).map(|v| (v * 255.0).round() as i32);
            let e = (0..3)
                .map(|k| (i32::from(o[k]) - want[k]).unsigned_abs() as u8)
                .collect::<Vec<_>>();
            off += usize::from(e.iter().any(|v| *v > 2));
            all.extend(e);
        }
        all.sort_unstable();
        (
            all[all.len() * 99 / 100],
            *all.last().unwrap(),
            off as f64 / out.len() as f64,
        )
    }

    /// 테스트가 만든 LUT 폴더의 파일을 지운다(테스트 전부터 있던 것은 둔다).
    fn remove_if_new(name: &str, existed: bool) {
        if !existed {
            std::fs::remove_file(crate::hdr::lut_dir().join(name)).unwrap();
        }
    }

    #[test]
    fn separable_modes_match_filmcraft_on_every_8bit_pair() {
        // 빨강과 초록 채널에 (층, 아래)의 65 536 짝이 모두 있다.
        let (mut layer, mut below) = (Vec::new(), Vec::new());
        for y in 0..=255u8 {
            for x in 0..=255u8 {
                layer.push([x, y, x ^ y, 255]);
                below.push([y, x, x.wrapping_add(y), 255]);
            }
        }
        for mode in Blend::ALL.into_iter().filter(|m| separable(*m).is_some()) {
            let out = run(mode, &layer, &below, true);
            let (_, max, _) = errors(mode, &layer, &below, &out);
            assert!(max <= 1, "{mode:?} differs by {max}");
        }
    }

    #[test]
    fn dissolve_draws_where_the_static_pattern_is_below_the_alpha() {
        let existed = crate::hdr::lut_dir().join(dissolve_name((W, H))).is_file();
        prepare(Blend::Dissolve, (W, H)).unwrap();
        // 알파는 열마다 0–255.
        let layer: Vec<[u8; 4]> = random_colours(1, (W * H) as usize)
            .into_iter()
            .enumerate()
            .map(|(i, c)| [c[0], c[1], c[2], (i % W as usize) as u8])
            .collect();
        let below = random_colours(2, (W * H) as usize);
        let out = run(Blend::Dissolve, &layer, &below, true);
        let mut drawn = 0;
        for (i, ((s, b), o)) in layer.iter().zip(&below).zip(&out).enumerate() {
            let (x, y) = ((i % W as usize) as u64, (i / W as usize) as u64);
            // FilmCraft: hash2 < sa이면 층의 색을 그대로 그린다.
            let draw = (hash2(x, y) as f64 / f64::from(1 << 24)) < f64::from(s[3]) / 255.0;
            drawn += usize::from(draw);
            let want = if draw { s } else { b };
            assert_eq!(o[..3], want[..3], "({x}, {y}) alpha {}", s[3]);
        }
        // 그리는 비율은 평균 알파(127.5/255)와 같다.
        let share = drawn as f64 / out.len() as f64;
        assert!((share - 0.5).abs() < 0.01, "{share}");
        remove_if_new(&dissolve_name((W, H)), existed);
    }

    #[test]
    fn darker_and_lighter_color_pick_the_whole_pixel_by_luminance() {
        let (layer, below) = (random_colours(3, (W * H) as usize), random_colours(4, (W * H) as usize));
        for mode in [Blend::DarkerColor, Blend::LighterColor] {
            let out = run(mode, &layer, &below, true);
            assert!(
                out.iter()
                    .zip(layer.iter().zip(&below))
                    .all(|(o, (s, b))| o == s || o == b),
                "{mode:?} mixes pixels"
            );
            let (p99, _, off) = errors(mode, &layer, &below, &out);
            assert!(p99 == 0 && off < 0.003, "{mode:?}: p99 {p99}, {off} off");
        }
    }

    #[test]
    fn color_and_luminosity_follow_filmcraft_within_the_cube_error() {
        let existed = crate::hdr::lut_dir().join(YCC_CUBE).is_file();
        prepare(Blend::Color, (W, H)).unwrap();
        let (layer, below) = (random_colours(5, (W * H) as usize), random_colours(6, (W * H) as usize));
        for mode in [Blend::Color, Blend::Luminosity] {
            let out = run(mode, &layer, &below, true);
            let (p99, max, _) = errors(mode, &layer, &below, &out);
            assert!(p99 <= 3 && max <= 16, "{mode:?}: p99 {p99}, max {max}");
        }
        remove_if_new(YCC_CUBE, existed);
    }

    #[test]
    fn hue_and_saturation_follow_filmcraft_within_the_chroma_error() {
        let existed = crate::hdr::lut_dir().join(HUE_CUBE).is_file();
        prepare(Blend::Hue, (W, H)).unwrap();
        let (mut layer, mut below) = (random_colours(7, (W * H) as usize), random_colours(8, (W * H) as usize));
        // 회색 방향은 회색이 된다(SetSat의 0).
        for i in 0..64 {
            let g = (i * 4) as u8;
            layer[i] = [g, g, g, 255];
            below[64 + i] = [g, g, g, 255];
        }
        for mode in [Blend::Hue, Blend::Saturation] {
            let out = run(mode, &layer, &below, true);
            let (p99, max, _) = errors(mode, &layer, &below, &out);
            assert!(p99 <= 3 && max <= 50, "{mode:?}: p99 {p99}, max {max}");
        }
        remove_if_new(HUE_CUBE, existed);
    }

    #[test]
    fn blending_over_transparency_mixes_only_where_there_is_something_below() {
        let n = (W * H) as usize;
        // 층의 알파는 열마다, 아래의 알파는 줄마다 0–255.
        let layer: Vec<[u8; 4]> = random_colours(9, n)
            .into_iter()
            .enumerate()
            .map(|(i, c)| [c[0], c[1], c[2], (i % W as usize) as u8])
            .collect();
        let below: Vec<[u8; 4]> = random_colours(10, n)
            .into_iter()
            .enumerate()
            .map(|(i, c)| [c[0], c[1], c[2], (i / W as usize) as u8])
            .collect();
        for mode in [Blend::Normal, Blend::Multiply, Blend::Screen] {
            let out = run(mode, &layer, &below, false);
            let mut worst = 0f64;
            for ((s, b), o) in layer.iter().zip(&below).zip(&out) {
                let f = |v: u8| f64::from(v) / 255.0;
                let (sa, da) = (f(s[3]), f(b[3]));
                let a = sa + da - sa * da;
                worst = worst.max((f(o[3]) - a).abs() * 255.0);
                if a < 0.1 {
                    continue;
                }
                for k in 0..3 {
                    // 스트레이트 알파: X = s·(1 − da) + M·da를 알파 sa로 얹는다.
                    let m = if mode == Blend::Normal {
                        f(s[k])
                    } else {
                        sep(mode, f(b[k]), f(s[k]))
                    };
                    let x = f(s[k]) * (1.0 - da) + m * da;
                    let want = (sa * x + (1.0 - sa) * da * f(b[k])) / a;
                    worst = worst.max((f(o[k]) - want).abs() * 255.0);
                }
            }
            assert!(worst <= 3.0, "{mode:?} differs by {worst}");
        }
    }
}
