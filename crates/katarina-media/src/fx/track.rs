//! 다른 비디오 트랙을 읽는 효과: 트랙 매트 키, 복합 흐림, 그레이디언트 와이프(레거시)(FilmCraft
//! `crates/render/src/vfx/color.rs` `track_matte`, `vfx/blur.rs` `compound`, `vfx/stylize.rs` `gradient_wipe`).
//!
//! FilmCraft는 읽는 트랙을 그 트랙만 그린 출력 크기의 그림(곱한 투명도의 선형 빛)으로 받아, 층의 픽셀마다 그 픽셀이
//! 놓이는 출력 자리(모션)에서 읽는다. 여기서는 효과를 모션 뒤의 출력 크기 층 그림에 건다([`on_track`]): 픽셀마다
//! 읽는 자리가 같아 트랙 매트 키와 늘이는 그레이디언트 와이프(기본)는 같은 결과다. 다른 점:
//! - 효과 목록에서 이 효과 뒤에 그림을 옮기거나 투명도를 읽는 효과가 있으면(예: 트랙 매트 키 뒤의 가우시안 흐림)
//!   그 효과가 먼저 걸린다.
//! - 그레이디언트 타일·중앙 배치와 맵을 늘이지 않는 복합 흐림은 층이 화면과 같은 크기로 놓일 때만 같다.
//! - 복합 흐림은 출력 픽셀에서 흐리므로(반경은 층의 배율만큼 키운다) 화면보다 작은 층의 가장자리가 바깥으로 번진다.
//!
//! 트랙을 고르지 않은 복합 흐림과 그레이디언트 와이프는 층 자신의 밝기를 읽는 보통 효과다([`video`]).

use katarina_core::{Fx, FxKind};

use super::{label, masked, num};

/// 16비트 sRGB 값(`val`)을 선형 빛으로.
const DEC: &str = "65535*if(lte(val/65535,0.04045),val/65535/12.92,pow((val/65535+0.055)/1.055,2.4))";
/// 16비트 선형 빛(`val`)을 sRGB 0–1로.
const ENC: &str = "if(lte(val/65535,0.0031308),12.92*val/65535,1.055*pow(val/65535,1/2.4)-0.055)";

/// 겹쳐 그린 그림(YUV)을 RGB로(조정 레이어와 같은 색 행렬).
const TO_RGB: &str = "scale=iw:ih:in_color_matrix=bt601:in_range=tv";
/// RGB를 겹쳐 그리는 그림으로 되돌린다.
const TO_LAYER: &str = "scale=out_color_matrix=bt601:out_range=tv,format=yuva444p";

/// 복합 흐림의 흐림 단계(최대 흐림에 곱한다, FilmCraft `variable_blur`).
const LEVELS: [f64; 5] = [0.0, 0.125, 0.25, 0.5, 1.0];

/// 트랙을 고르지 않은 복합 흐림과 그레이디언트 와이프: 층 자신의 밝기를 읽는다. 다른 트랙을 읽으면 그래프가
/// 층 그림에 따로 건다([`on_track`]).
pub(super) fn video(fx: &Fx) -> Option<String> {
    match fx.kind {
        FxKind::TrackMatteKey => None,
        FxKind::CompoundBlur if fx.track().is_none() && fx.value(0) == 0 => {
            let sigma = fx.real(1) * 0.5;
            (sigma > 0.3).then(|| {
                let p = label();
                format!(
                    "split=2[{p}i][{p}k];[{p}k]{}[{p}m];[{p}i]{}",
                    blur_map(fx.value(3) == 1),
                    compound(&format!("{p}m"), (sigma, sigma), &p)
                )
            })
        }
        FxKind::GradientWipeLegacy if fx.track().is_none() && fx.value(2) == 0 => {
            (fx.value(0) > 0).then(|| masked(&format!("{},format=gbrap", alpha_of_luma(&wipe(fx)))))
        }
        _ => None,
    }
}

/// 효과 `fx`(다른 트랙을 읽는 것)를 출력 크기의 층 그림 `[picture]`에 걸어 `[out]`을 내는 필터 문장들. 두 그림은 곧은
/// 투명도이고 `[track]`은 읽는 트랙만 그린 그림이다(같은 크기, 같은 장 수). `scale`은 층의 픽셀 하나가 출력에서 차지하는
/// (가로, 세로) 크기다(복합 흐림의 반경).
pub(crate) fn on_track(fx: &Fx, picture: &str, track: &str, out: &str, scale: (f64, f64)) -> String {
    let p = label();
    // 투명도만 곱하는 효과: 트랙 그림에서 가림판(투명도)을 만들어 층의 투명도에 곱한다. 두 투명도를 회색 그림으로 곱해
    // 층에 되돌린다(`blend`는 가림판의 프레임 속성(색 범위, 곱한 투명도)을 결과에 옮긴다).
    let multiply = |mask: String| {
        format!(
            "[{track}]{mask},alphaextract[{p}m];[{picture}]format=yuva444p,split[{p}i][{p}o];[{p}o]alphaextract[{p}a];\
             [{p}a][{p}m]blend=all_mode=multiply[{p}k];[{p}i][{p}k]alphamerge[{out}]"
        )
    };
    let luma = |v: &str| format!("{TO_RGB},{},format=yuva444p", alpha_of_luma(v));
    match fx.kind {
        FxKind::TrackMatteKey => {
            let reverse = fx.value(2) == 1;
            match (fx.value(1) == 1, reverse) {
                (true, false) => multiply(luma(ENC)),
                (true, true) => multiply(luma(&format!("1-({ENC})"))),
                (false, false) => multiply("format=yuva444p".into()),
                (false, true) => multiply("format=yuva444p,lutyuv=a='255-val'".into()),
            }
        }
        FxKind::GradientWipeLegacy => multiply(luma(&wipe(fx))),
        FxKind::CompoundBlur => {
            let sigma = fx.real(1) * 0.5;
            format!(
                "[{track}]{TO_RGB},{}[{p}m];[{picture}]{TO_RGB},format=gbrap,{},{TO_LAYER}[{out}]",
                blur_map(fx.value(3) == 1),
                compound(&format!("{p}m"), (sigma * scale.0, sigma * scale.1), &p)
            )
        }
        _ => format!("[{picture}]null[{out}]"),
    }
}

/// RGB 그림의 휘도(곱한 투명도의 선형 빛, BT.709)를 sRGB로 인코딩한 값을 식 `v`(0–1, 그 값은 `ENC` 안의 `val`)로
/// 바꿔 투명도에 쓴다(16비트 RGB를 낸다). FilmCraft `linear_to_srgb(luma(s))`.
fn alpha_of_luma(v: &str) -> String {
    format!(
        "format=gbrap16le,lutrgb=r='{DEC}':g='{DEC}':b='{DEC}',\
         premultiply=inplace=1,colorchannelmixer=ar=0.2126:ag=0.7152:ab=0.0722:aa=0,lutrgb=a='65535*clip({v},0,1)'"
    )
}

/// 그레이디언트 와이프의 투명도(FilmCraft `wipe_alpha`): 그레이디언트 g(반전하면 1 − g)가 완료 c보다 낮은 곳부터
/// 사라지고, 부드러움 s가 있으면 g − c(1 + s) + s를 s로 나눈 만큼.
fn wipe(fx: &Fx) -> String {
    let (c, s) = (fx.real(0) / 100.0, fx.real(1) / 100.0);
    let g = if fx.value(4) == 1 {
        format!("(1-({ENC}))")
    } else {
        format!("({ENC})")
    };
    if s <= 1e-4 {
        format!("gte({g},{})", num(c))
    } else {
        format!("({g}-{})/{}", num(c * (1.0 + s) - s), num(s))
    }
}

/// 복합 흐림의 맵: RGB 그림의 휘도를 인코딩한 값(반전하면 1에서 뺀 값)을 네 채널 모두에 쓴 8비트 그림.
fn blur_map(invert: bool) -> String {
    let v = if invert { format!("1-({ENC})") } else { ENC.to_string() };
    format!(
        "{},format=gbrap,colorchannelmixer=rr=0:gg=0:bb=0:ra=1:ga=1:ba=1",
        alpha_of_luma(&v)
    )
}

/// 곧은 투명도의 8비트 그림을 맵 `[map]`(0–1)만큼 흐린다(FilmCraft `variable_blur`): 곱한 투명도로 최대 흐림의
/// 0, 1/8, 1/4, 1/2, 1배로 흐린 그림들을 만들고, 맵이 놓인 두 단계 사이를 섞는다(앞 단계부터 차례로 섞으면 같다).
/// `sigma`는 (가로, 세로) 최대 표준 편차(픽셀)다.
fn compound(map: &str, sigma: (f64, f64), p: &str) -> String {
    let mut out = format!(
        "premultiply=inplace=1,split=5[{p}c0][{p}c1][{p}c2][{p}c3][{p}c4];[{map}]split=4[{p}n1][{p}n2][{p}n3][{p}n4]"
    );
    for i in 1..5 {
        let (lo, hi) = (LEVELS[i - 1], LEVELS[i]);
        let step = format!("255*clip((val/255-{})/{},0,1)", num(lo), num(hi - lo));
        out.push_str(&format!(
            ";[{p}c{i}]gblur=sigma={}:sigmaV={}[{p}g{i}];[{p}n{i}]lutrgb=r='{step}':g='{step}':b='{step}':a='{step}'[{p}k{i}]",
            num(sigma.0 * hi),
            num(sigma.1 * hi),
        ));
    }
    out.push_str(&format!(";[{p}c0][{p}g1][{p}k1]maskedmerge=planes=15[{p}r1]"));
    for i in 2..5 {
        out.push_str(&format!(
            ";[{p}r{}][{p}g{i}][{p}k{i}]maskedmerge=planes=15[{p}r{i}]",
            i - 1
        ));
    }
    out.push_str(&format!(
        ";[{p}r4]setparams=alpha_mode=premultiplied,unpremultiply=inplace=1"
    ));
    out
}
