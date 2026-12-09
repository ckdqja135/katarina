//! 색·이미지 컨트롤 효과: 추출, 채널 흐림, 인터레이스 깜박임 줄이기, ASC CDL, 비디오 리미터, 채널 혼합, 색상 패스,
//! 색상 바꾸기, 알파 조정, 로고 잘라내기, 가장자리 찾기, Cineon 변환기, 색상 엠보스와 사용 안 함 폴더의 색상 유지,
//! 색상 변경, 색상 균형, 3방향 색상 교정기, 중앙값, 엠보스(FilmCraft `crates/render/src/gpufx.rs`, `vfx/color.rs`,
//! `effects.rs`의 식).
//!
//! 픽셀의 색 하나로 정해지는 부드러운 색 바꿈은 3D LUT 파일로 굽는다(색 보정과 같다). 경계가 날카로운 가림판(색상
//! 패스·바꾸기)은 `geq`로 정확히 계산한다. FilmCraft가 선형 빛으로 계산하는 곳(휘도, 가장자리 찾기, 엠보스)은
//! 16비트에서 sRGB를 풀어 계산한다.

use katarina_core::grade::{self, linear_to_srgb, srgb_to_linear};
use katarina_core::{Fx, FxKind};

use super::{LUMA, baked_lut, hash_of, label, mixed, num, per_channel, rgb};

/// 이 묶음의 비디오 효과 하나의 필터. 아무것도 바꾸지 않는 값이면 `None`.
pub(super) fn video(fx: &Fx, size: (u32, u32)) -> Option<String> {
    match fx.kind {
        FxKind::Extract => Some(extract(fx)),
        FxKind::ChannelBlur => channel_blur(fx, size),
        FxKind::ReduceInterlaceFlicker => {
            // 세로로만 흐린다(가장자리 픽셀 반복).
            let sigma = fx.real(0).min(1024.0);
            (sigma > 0.3).then(|| format!("gblur=sigma=0.001:sigmaV={}", num(sigma)))
        }
        FxKind::AscCdl => asc_cdl(fx),
        FxKind::VideoLimiter => video_limiter(fx),
        FxKind::ChannelMix => channel_mix(fx),
        FxKind::ColorPass => Some(color_pass(fx)),
        FxKind::ColorReplace => Some(color_replace(fx)),
        FxKind::AlphaAdjust => alpha_adjust(fx),
        FxKind::LogoCutout => Some(logo_cutout(fx)),
        FxKind::FindEdges => find_edges(fx),
        FxKind::CineonConverter => cineon(fx),
        FxKind::ColorEmboss => color_emboss(fx),
        FxKind::LeaveColor => leave_color(fx),
        FxKind::ChangeToColor => change_to_color(fx),
        FxKind::ColorBalance => color_balance(fx),
        FxKind::ThreeWayColorCorrector => three_way(fx),
        // 채널마다 (2r + 1)² 정사각형의 중앙값, 가장자리 픽셀 반복.
        FxKind::Median => (fx.value(0) > 0).then(|| format!("median=radius={}", fx.value(0))),
        FxKind::Emboss => emboss(fx),
        _ => None,
    }
}

type Rgb = [f32; 3];

/// 소수 열두 자리(작은 상수의 정밀도가 필요한 식).
fn fine(v: f64) -> String {
    format!("{v:.12}")
}

fn luma(c: Rgb) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// 0xRRGGBB → 0–1.
fn unit(color: i32) -> Rgb {
    rgb(color).map(|v| v as f32 / 255.0)
}

/// FilmCraft의 휘도(선형 빛의 BT.709 휘도를 다시 인코딩한 것)를 세 채널에 쓰는 3D LUT. 감마가 걸린 값의 휘도
/// ([`LUMA`])와 달리 순수한 빨강이 0.21이 아니라 0.50이다.
fn luma_cube() -> String {
    let name = format!("{}luma-v1.cube", crate::hdr::FX_PREFIX);
    baked_lut(&name, 33, |c| {
        let l = luma(c.map(srgb_to_linear));
        [linear_to_srgb(l.max(0.0)); 3]
    })
}

/// 값들(`values`)의 해시로 이름을 지은 3D LUT 파일 `fx-{what}-….cube`에 `f`를 굽는다.
fn cube(what: &str, values: impl std::hash::Hash, f: impl Fn(Rgb) -> Rgb) -> String {
    let name = format!("{}{what}-{:016x}.cube", crate::hdr::FX_PREFIX, hash_of(values));
    baked_lut(&name, 33, f)
}

/// 16비트로 바꾸고 sRGB를 풀어 선형 빛으로.
pub(super) const TO_LINEAR16: &str = "format=gbrap16le,lutrgb=\
    r='round(65535*if(lte(val/65535,0.04045),val/65535/12.92,pow((val/65535+0.055)/1.055,2.4)))':\
    g='round(65535*if(lte(val/65535,0.04045),val/65535/12.92,pow((val/65535+0.055)/1.055,2.4)))':\
    b='round(65535*if(lte(val/65535,0.04045),val/65535/12.92,pow((val/65535+0.055)/1.055,2.4)))'";

/// 선형 빛(16비트)을 sRGB로 인코딩해 8비트로.
pub(super) const FROM_LINEAR16: &str = "lutrgb=\
    r='round(65535*if(lte(val/65535,0.0031308),12.92*val/65535,1.055*pow(val/65535,1/2.4)-0.055))':\
    g='round(65535*if(lte(val/65535,0.0031308),12.92*val/65535,1.055*pow(val/65535,1/2.4)-0.055))':\
    b='round(65535*if(lte(val/65535,0.0031308),12.92*val/65535,1.055*pow(val/65535,1/2.4)-0.055))',format=gbrap";

/// 초록 평면만 `geq`로 계산하고(빨강·파랑은 0) 그것을 빨강·파랑에 복사한다(세 평면이 같은 값일 때 한 번만 계산한다).
fn grey_geq(expr: &str, alpha: &str) -> String {
    format!("geq=r=0:g='{expr}':b=0:a='{alpha}',colorchannelmixer=rr=0:rg=1:bb=0:bg=1")
}

/// 추출(FilmCraft `Extract`): 휘도(선형 빛)가 검정·흰색 입력 레벨 사이면 흰색, 밖이면 검정(부드러움만큼 번진다). 결과는
/// 선형 빛의 회색이라 인코딩해 쓴다.
fn extract(fx: &Fx) -> String {
    let (lo, hi, softness) = (fx.real(0), fx.real(1), fx.real(2));
    let inside = if softness <= 0.0 {
        format!("gt(val,{})*lt(val,{})", num(lo), num(hi))
    } else {
        let soft = num(softness / 100.0 * 0.2 + 1e-4);
        format!(
            "min(clip((val/255-{})/{soft},0,1),clip(({}-val/255)/{soft},0,1))",
            num(lo / 255.0),
            num(hi / 255.0)
        )
    };
    let v = if fx.value(3) == 1 {
        format!("(1-{inside})")
    } else {
        format!("({inside})")
    };
    let encoded = format!("round(255*if(lte({v},0.0031308),12.92*{v},1.055*pow({v},1/2.4)-0.055))");
    format!("{},{}", luma_cube(), per_channel(&encoded))
}

/// 채널 흐림(FilmCraft `channel_blur`): 빨강·녹색·파랑·알파를 따로 흐린다(곱한 투명도로, 흐림 하나가 표준 편차 0.5
/// 픽셀). 가장자리 픽셀을 반복하지 않으면 그림 밖을 투명으로 본다.
fn channel_blur(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let (across, down) = match fx.value(5) {
        1 => (true, false),
        2 => (false, true),
        _ => (true, true),
    };
    // gbrap의 평면 비트: 초록 1, 파랑 2, 빨강 4, 알파 8.
    let blurs: Vec<(u32, f64)> = [(4, 0), (1, 1), (2, 2), (8, 3)]
        .into_iter()
        .map(|(plane, i)| (plane, (fx.real(i) * 0.5).min(1024.0)))
        .filter(|(_, sigma)| *sigma > 0.3)
        .collect();
    if blurs.is_empty() {
        return None;
    }
    let mut filters = vec!["premultiply=inplace=1".to_string()];
    for (plane, sigma) in &blurs {
        // 0은 "가로와 같다"는 뜻이라 쓰지 않는 방향은 아주 작은 값으로 준다.
        filters.push(format!(
            "gblur=sigma={}:sigmaV={}:planes={plane}",
            num(if across { *sigma } else { 1e-3 }),
            num(if down { *sigma } else { 1e-3 })
        ));
    }
    filters.push("unpremultiply=inplace=1".into());
    let chain = filters.join(",");
    if fx.value(4) == 1 {
        return Some(chain);
    }
    let m = (blurs.iter().map(|b| b.1).fold(0.0, f64::max) * 3.0).ceil() as u32;
    Some(format!(
        "pad=iw+{0}:ih+{0}:{m}:{m}:black@0,{chain},crop={1}:{2}:{m}:{m}",
        2 * m,
        size.0,
        size.1
    ))
}

/// 채도 `sat`(BT.709 휘도 둘레로 늘리기)의 `colorchannelmixer` 계수. FFmpeg가 받는 ±2를 넘으면 `None`.
fn saturation_mixer(sat: f64) -> Option<String> {
    const W: [f64; 3] = [0.2126, 0.7152, 0.0722];
    let names = [["rr", "rg", "rb"], ["gr", "gg", "gb"], ["br", "bg", "bb"]];
    let mut parts = Vec::new();
    for (row, names) in names.iter().enumerate() {
        for (col, name) in names.iter().enumerate() {
            let v = (1.0 - sat) * W[col] + if row == col { sat } else { 0.0 };
            if v.abs() > 2.0 {
                return None;
            }
            parts.push(format!("{name}={}", num(v)));
        }
    }
    Some(format!("colorchannelmixer={}", parts.join(":")))
}

/// ASC CDL(FilmCraft `cdl`): 채널마다 clamp(값 × 기울기 + 오프셋)^파워, 그 뒤 휘도 둘레의 채도(끝에서 0–1로 자른다).
fn asc_cdl(fx: &Fx) -> Option<String> {
    let (slope, offset, power) = (
        [0, 3, 6].map(|i| fx.real(i)),
        [1, 4, 7].map(|i| fx.real(i)),
        [2, 5, 8].map(|i| fx.real(i).max(0.0)),
    );
    let sat = fx.real(9);
    let mut filters = Vec::new();
    if slope != [1.0; 3] || offset != [0.0; 3] || power != [1.0; 3] {
        let channel = |k: usize| {
            format!(
                "round(255*pow(clip(val/255*{}+{},0,1),{}))",
                num(slope[k]),
                num(offset[k]),
                num(power[k])
            )
        };
        filters.push(format!(
            "lutrgb=r='{}':g='{}':b='{}'",
            channel(0),
            channel(1),
            channel(2)
        ));
    }
    if sat != 1.0 {
        // 계수가 ±2를 넘는 큰 채도는 LUT로 굽는다(선형 식을 자른 것이라 거의 그대로다).
        filters.push(saturation_mixer(sat).unwrap_or_else(|| {
            let s = sat as f32;
            cube("cdl-sat", fx.value(9), |v| {
                let l = luma(v);
                v.map(|q| (l + s * (q - l)).clamp(0.0, 1.0))
            })
        }));
    }
    (!filters.is_empty()).then(|| filters.join(","))
}

/// FilmCraft의 무릎: `v`가 `max·(1 − comp)`을 넘으면 `max`에 지수로 다가간다.
fn knee(v: f32, max: f32, comp: f32) -> f32 {
    let k = max * (1.0 - comp);
    if comp <= 0.0 || v <= k {
        return v.min(max);
    }
    let r = max - k;
    k + r * (1.0 - (-(v - k) / r).exp())
}

/// 비디오 리미터의 한 색(FilmCraft `limit`, 인코딩한 값): 휘도를 무릎으로 누르고, 채널이 0–최대를 넘지 않게 색차를
/// 줄인다(스마트 제한은 그것도 무릎으로).
fn limit(v: Rgb, max: f32, comp: f32, axis: i32) -> Rgb {
    let (kr, kb) = (0.2126f32, 0.0722f32);
    let y0 = luma(v);
    let (mut y, mut cb, mut cr) = (y0, (v[2] - y0) / 1.8556, (v[0] - y0) / 1.5748);
    let to_rgb = |y: f32, cb: f32, cr: f32| {
        let r = y + 2.0 * (1.0 - kr) * cr;
        let b = y + 2.0 * (1.0 - kb) * cb;
        let g = (y - kr * r - kb * b) / (1.0 - kr - kb);
        [r, g, b]
    };
    if axis != 1 {
        y = knee(y.max(0.0), max, comp);
    }
    if axis != 0 {
        let mut s = 1.0f32;
        for ch in to_rgb(y, cb, cr) {
            let d = ch - y;
            if ch > max && d > 1e-6 {
                s = s.min(((max - y) / d).max(0.0));
            }
            if ch < 0.0 && d < -1e-6 {
                s = s.min((y / -d).max(0.0));
            }
        }
        if axis == 3 && s < 1.0 - 1e-4 {
            s = knee(s, 1.0, comp.max(0.03)).min(1.0);
        }
        cb *= s;
        cr *= s;
    }
    to_rgb(y, cb, cr).map(|q| q.clamp(0.0, max))
}

/// 비디오 리미터(FilmCraft `video_limiter`): 색 하나의 바꿈이라 LUT로 굽는다. 8비트 그림은 이미 0–255라 클립 레벨
/// 위의 값은 없고, 무릎과 색역 밖의 색차만 듣는다. 색역 경고는 바뀐 픽셀을 경고 색상으로 칠한다.
fn video_limiter(fx: &Fx) -> Option<String> {
    let max = 1.0 + fx.value(0) as f32 / 100.0;
    let comp = [0.0f32, 0.03, 0.05, 0.10, 0.20][fx.value(1) as usize];
    let axis = fx.value(2);
    let warn = fx.value(3) == 1;
    // 무릎이 1 위에서 시작하면(또는 색차만 줄이면) 0–1의 색은 그대로다.
    if !warn && (comp <= 0.0 || max * (1.0 - comp) >= 1.0 || axis == 1) {
        return None;
    }
    let values: Vec<i32> = (0..3).map(|i| fx.value(i)).collect();
    let limited = cube("limit", &values, |v| limit(v, max, comp, axis));
    if !warn {
        return Some(limited);
    }
    // 바뀐 정도(가장 많이 바뀐 채널, 1e-4가 0.1)를 굽고 그 문턱(약 1e-4)을 넘는 곳을 경고 색상으로.
    let changed = cube("limitw", &values, |v| {
        let out = limit(v, max, comp, axis);
        let d = (0..3).map(|k| (out[k] - v[k]).abs()).fold(0.0, f32::max);
        [(d * 1000.0).min(1.0); 3]
    });
    let [r, g, b] = rgb(fx.value(4));
    let p = label();
    Some(format!(
        "split=3[{p}l][{p}c][{p}k];[{p}l]{limited}[{p}o];[{p}c]lutrgb=r={r}:g={g}:b={b}[{p}w];\
         [{p}k]{changed},{}[{p}m];[{p}o][{p}w][{p}m]maskedmerge=planes=7",
        per_channel("255*gt(val,25)")
    ))
}

/// 채널 혼합(FilmCraft `ChannelMix`): 출력 채널마다 입력 세 채널의 합 + 상수(인코딩한 값, 끝에서 0–1로 자른다). 단색이면
/// 세 줄이 모두 빨강 줄이다. 상수는 불투명하게 만든 알파를 입력으로 써서 더한다(`colorchannelmixer`는 끝에서만 자른다).
fn channel_mix(fx: &Fx) -> Option<String> {
    let mut m = [0, 1, 2].map(|row| [0, 1, 2, 3].map(|col| fx.real(4 * row + col) / 100.0));
    if fx.value(12) == 1 {
        m = [m[0]; 3];
    }
    if m == [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]] {
        return None;
    }
    let names = ["r", "g", "b", "a"];
    let mut terms = Vec::new();
    for (row, out) in names.iter().take(3).enumerate() {
        for (col, input) in names.iter().take(3).enumerate() {
            terms.push(format!("{out}{input}={}", num(m[row][col])));
        }
    }
    let mixer = format!("colorchannelmixer={}", terms.join(":"));
    if m.iter().all(|row| row[3] == 0.0) {
        return Some(mixer);
    }
    let p = label();
    Some(format!(
        "split=2[{p}o][{p}e];[{p}e]lutrgb=a=255,{mixer}:ra={}:ga={}:ba={}:aa=1[{p}d];[{p}d][{p}o]\
         blend=c0_mode=normal:c1_mode=normal:c2_mode=normal:c3_mode=normal:c3_opacity=0",
        num(m[0][3]),
        num(m[1][3]),
        num(m[2][3])
    ))
}

/// `key`(0–1)까지의 RGB 거리(`geq`, 인코딩한 값).
fn distance_to(key: Rgb) -> String {
    format!(
        "sqrt(pow(r(X,Y)/255-{},2)+pow(g(X,Y)/255-{},2)+pow(b(X,Y)/255-{},2))",
        num(f64::from(key[0])),
        num(f64::from(key[1])),
        num(f64::from(key[2]))
    )
}

/// 색상 패스(FilmCraft `ColorPass`): 색상과의 거리가 1.2 × 유사성 안인 픽셀만 남고(반전이면 거꾸로) 나머지는 휘도의
/// 회색이 된다. 경계가 날카로워 가림판은 픽셀마다 계산한다.
fn color_pass(fx: &Fx) -> String {
    let op = if fx.value(2) == 1 { "lte" } else { "gt" };
    let mask = format!(
        "255*{op}({},{})",
        distance_to(unit(fx.value(0))),
        num(fx.real(1) / 100.0 * 1.2)
    );
    let p = label();
    format!(
        "split=3[{p}o][{p}g][{p}k];[{p}g]{}[{p}l];[{p}k]{}[{p}m];[{p}o][{p}l][{p}m]maskedmerge=planes=7",
        luma_cube(),
        grey_geq(&mask, "255")
    )
}

/// 색상 바꾸기(FilmCraft `ColorReplace`): 대상 색상과 가까운 만큼(부드러운 계단) 바꿀 색으로 섞는다. 바꿀 색은 단색이면
/// 색상 바꾸기 그대로, 아니면 그 색조·채도에 픽셀의 HSL 밝기다(LUT로 굽는다).
fn color_replace(fx: &Fx) -> String {
    let sim = fx.real(0) / 100.0 * 1.2;
    let (e0, e1) = (0.85 * sim, sim.max(1e-4));
    let mask = format!(
        "st(0,clip(({}-{})/{},0,1));round(255*(1-ld(0)*ld(0)*(3-2*ld(0))))",
        distance_to(unit(fx.value(2))),
        num(e0),
        num((e1 - e0).max(1e-6))
    );
    let replace = unit(fx.value(3));
    let target = if fx.value(1) == 1 {
        let [r, g, b] = rgb(fx.value(3));
        format!("lutrgb=r={r}:g={g}:b={b}")
    } else {
        let hsl = grade::rgb_to_hsl(replace[0], replace[1], replace[2]);
        cube("replace", fx.value(3), |v| {
            let l = grade::rgb_to_hsl(v[0], v[1], v[2])[2];
            grade::hsl_to_rgb(hsl[0], hsl[1], l)
        })
    };
    let p = label();
    format!(
        "split=3[{p}o][{p}c][{p}k];[{p}c]{target}[{p}t];[{p}k]{}[{p}m];[{p}o][{p}t][{p}m]maskedmerge=planes=7",
        grey_geq(&mask, "255")
    )
}

/// 알파 조정(FilmCraft `AlphaAdjust`): 알파(무시하면 1, 반전하면 1 − 알파) × 불투명도. 마스크만이면 그 알파를 불투명한
/// 회색으로 보인다.
fn alpha_adjust(fx: &Fx) -> Option<String> {
    let opacity = fx.real(0) / 100.0;
    let (ignore, invert, mask) = (fx.value(1) == 1, fx.value(2) == 1, fx.value(3) == 1);
    if opacity >= 1.0 && !ignore && !invert && !mask {
        return None;
    }
    let alpha = match (ignore, invert) {
        (false, false) => "val",
        (true, false) => "255",
        (false, true) => "(255-val)",
        (true, true) => "0",
    };
    let mut chain = format!("lutrgb=a='clip(round({alpha}*{}),0,255)'", num(opacity));
    if mask {
        chain.push_str(",colorchannelmixer=rr=0:rg=0:rb=0:ra=1:gr=0:gg=0:gb=0:ga=1:br=0:bg=0:bb=0:ba=1,lutrgb=a=255");
    }
    Some(chain)
}

/// 로고 잘라내기(FilmCraft `logo_cutout`): 배경색에서 색역 끝까지 얼마나 떨어졌는지가 알파이고(임계값·부드러움),
/// 가장자리 색 번짐 제거는 배경에 얹었던 색을 되돌린다(배경 + (색 − 배경) / 알파).
fn logo_cutout(fx: &Fx) -> String {
    let bg: Rgb = match fx.value(0) {
        0 => [1.0; 3],
        1 => [0.0; 3],
        _ => unit(fx.value(1)),
    };
    let channels = ["r(X,Y)", "g(X,Y)", "b(X,Y)"];
    let far = match fx.value(0) {
        0 => "1-min(min(r(X,Y),g(X,Y)),b(X,Y))/255".to_string(),
        1 => "max(max(r(X,Y),g(X,Y)),b(X,Y))/255".to_string(),
        _ => {
            // 채널마다 |값 − 배경| / 그쪽으로 남은 폭(폭이 없는 쪽은 0).
            let term = |k: usize| {
                let b = f64::from(bg[k]);
                let up = if 1.0 - b > 1e-6 {
                    format!("({}/255-{})/{}", channels[k], num(b), num(1.0 - b))
                } else {
                    "0".into()
                };
                let down = if b > 1e-6 {
                    format!("({}-{}/255)/{}", num(b), channels[k], num(b))
                } else {
                    "0".into()
                };
                format!("if(gte({}/255,{}),{up},{down})", channels[k], num(b))
            };
            format!("clip(max(max({},{}),{}),0,1)", term(0), term(1), term(2))
        }
    };
    let th = fx.real(2) / 100.0;
    let soft = (fx.real(3) / 100.0).max(1e-3);
    let invert = fx.value(5) == 1;
    let a = format!("clip((ld(0)-{})/{},0,1)", num(th), num((1.0 - th).max(1e-3) * soft));
    let a = if invert { format!("(1-{a})") } else { a };
    let unmultiply = fx.value(4) == 1 && !invert;
    let colour = |k: usize| {
        if unmultiply {
            let b = num(f64::from(bg[k]));
            format!(
                "st(0,{far});round(255*if(gt(ld(0),0.0001),clip({b}+({}/255-{b})/ld(0),0,1),{}/255))",
                channels[k], channels[k]
            )
        } else {
            channels[k].to_string()
        }
    };
    format!(
        "geq=r='{}':g='{}':b='{}':a='st(0,{far});alpha(X,Y)*{a}'",
        colour(0),
        colour(1),
        colour(2)
    )
}

/// 가장자리 찾기(FilmCraft `find_edges`): 곱한 투명도로 잰 선형 빛 휘도의 소벨 크기(1까지)다. 반전하지 않으면 흰
/// 바탕에 어두운 선이다. 원본과 섞고(곱하지 않은 선형 값으로) 인코딩한다. 16비트에서 계산한다.
fn find_edges(fx: &Fx) -> Option<String> {
    let blend = fx.real(1) / 100.0;
    if blend >= 1.0 {
        return None;
    }
    let negate = if fx.value(0) == 1 {
        ""
    } else {
        ",lutrgb=r=negval:g=negval:b=negval"
    };
    let o = num(1.0 - blend);
    let p = label();
    // 곱한 투명도는 `premultiply` 대신 알파를 세 채널에 옮겨 곱한다(`premultiply`가 붙이는 표시가 다른 `blend`
    // 입력까지 곱하게 한다).
    Some(format!(
        "{TO_LINEAR16},split=2[{p}o][{p}e];[{p}e]split=2[{p}e1][{p}ea];\
         [{p}ea]colorchannelmixer=rr=0:gg=0:bb=0:ra=1:ga=1:ba=1[{p}am];[{p}e1]{LUMA}[{p}l];\
         [{p}l][{p}am]blend=c0_mode=multiply:c1_mode=multiply:c2_mode=multiply,sobel=planes=7{negate}[{p}d];\
         [{p}d][{p}o]blend=c0_opacity={o}:c1_opacity={o}:c2_opacity={o}:c3_opacity=0,{FROM_LINEAR16}"
    ))
}

/// Cineon 변환기(FilmCraft `cineon`): 채널마다 10비트 코드와 필름 감마(0.002 밀도/코드, 0.6)로 로그 ↔ 선형을 바꾼다.
fn cineon(fx: &Fx) -> Option<String> {
    let black = fx.real(1);
    let white = fx.real(3).max(black + 1.0);
    let (ib, iw) = (fx.real(2) / 255.0, fx.real(4) / 255.0);
    let gamma = fx.real(5).max(0.1);
    let roll = fx.real(6) / 255.0;
    let k = 0.002 / 0.6;
    let off = 10f64.powf((black - white) * k);
    let expr = match fx.value(0) {
        0 => {
            let o = format!(
                "{}+pow(max((pow(10,(val/255*1023-{})*{})-{})/{},0),{})*{}",
                fine(ib),
                fine(white),
                fine(k),
                fine(off),
                fine(1.0 - off),
                fine(1.0 / gamma),
                fine(iw - ib)
            );
            if roll > 1e-4 {
                let r0 = fine(1.0 - roll);
                format!(
                    "st(0,{o});round(255*clip(if(gt(ld(0),{r0}),{r0}+{roll}*(1-exp(-(ld(0)-{r0})/{roll})),ld(0)),0,1))",
                    roll = fine(roll)
                )
            } else {
                format!("round(255*clip({o},0,1))")
            }
        }
        1 => format!(
            "st(0,clip((val/255-{})/{},0,1));round(255*clip(({}+log(max(pow(ld(0),{})*{}+{},0.000001))*{})/1023,0,1))",
            fine(ib),
            fine((iw - ib).max(1e-4)),
            fine(white),
            fine(gamma),
            fine(1.0 - off),
            fine(off),
            fine(1.0 / (k * std::f64::consts::LN_10))
        ),
        _ => {
            if black == 95.0 && white == 685.0 {
                return None;
            }
            format!(
                "round(255*clip(((val/255*1023-{})/{}*590+95)/1023,0,1))",
                fine(black),
                fine(white - black)
            )
        }
    };
    Some(per_channel(&expr))
}

/// 엠보스의 두 표본 자리: 방향(°, 반시계, 0°는 오른쪽)으로 ±부조 픽셀.
fn emboss_offset(fx: &Fx) -> (String, String) {
    let (sin, cos) = fx.real(0).to_radians().sin_cos();
    let relief = fx.real(1);
    (num(cos * relief), num(-sin * relief))
}

/// 색상 엠보스(FilmCraft `color_emboss`): 방향으로 ±부조만큼 떨어진 두 곳(쌍선형, 가장자리 반복)의 선형 빛 휘도 차 ×
/// 2 × 대비를 색에 더하고, 원본과 섞는다. 휘도 차는 16비트에서 재고, FFmpeg의 `linearlight`(아래 + 2·(위 − ½))로 더한다.
fn color_emboss(fx: &Fx) -> Option<String> {
    let (contrast, blend) = (fx.real(2) / 100.0, fx.real(3) / 100.0);
    if fx.real(1) <= 0.0 || contrast <= 0.0 || blend >= 1.0 {
        return None;
    }
    let (dx, dy) = emboss_offset(fx);
    let top = format!(
        "round(32767.5+{}*(g(X+({dx}),Y+({dy}))-g(X-({dx}),Y-({dy}))))",
        num(contrast)
    );
    let p = label();
    let effect = format!(
        "split=2[{p}o][{p}e];[{p}e]{TO_LINEAR16},{LUMA},{}[{p}t];[{p}o]format=gbrap16le[{p}v];\
         [{p}t][{p}v]blend=c0_mode=linearlight:c1_mode=linearlight:c2_mode=linearlight:c3_mode=normal:c3_opacity=0,\
         format=gbrap",
        grey_geq(&top, "65535")
    );
    Some(mixed(&effect, 1.0 - blend))
}

/// 엠보스(FilmCraft `emboss`): 방향으로 ±부조만큼 떨어진 두 곳의 선형 빛 휘도 차 × 2 × 대비를 가운데 회색(인코딩한
/// 0.5)에 더한 회색이다. 원본과 섞는다.
fn emboss(fx: &Fx) -> Option<String> {
    let blend = fx.real(3) / 100.0;
    if blend >= 1.0 {
        return None;
    }
    let (dx, dy) = emboss_offset(fx);
    let grey = format!(
        "round(65535*clip(0.5+(g(X+({dx}),Y+({dy}))-g(X-({dx}),Y-({dy})))/65535*{},0,1))",
        num(2.0 * fx.real(2) / 100.0)
    );
    let effect = format!("{TO_LINEAR16},{LUMA},{},format=gbrap", grey_geq(&grey, "alpha(X,Y)"));
    Some(mixed(&effect, 1.0 - blend))
}

/// 색조 거리(0–0.5, 색상환을 돈다).
fn hue_distance(a: f32, b: f32) -> f32 {
    (a - b).abs().min(1.0 - (a - b).abs())
}

/// 색상 유지(FilmCraft `LeaveColor`): 색조가 유지할 색상에서 먼 만큼 선형 빛의 휘도 쪽으로 색을 뺀다.
fn leave_color(fx: &Fx) -> Option<String> {
    let amount = fx.real(0) as f32 / 100.0;
    if amount <= 0.0 {
        return None;
    }
    let key = unit(fx.value(1));
    let key_hue = grade::rgb_to_hsl(key[0], key[1], key[2])[0];
    let (tol, soft) = (fx.real(2) as f32 / 100.0, fx.real(3) as f32 / 100.0 + 1e-4);
    let values: Vec<i32> = (0..4).map(|i| fx.value(i)).collect();
    Some(cube("leave", values, |e| {
        let h = grade::rgb_to_hsl(e[0], e[1], e[2])[0];
        let keep = 1.0 - ((hue_distance(h, key_hue) * 2.0 - tol) / soft).clamp(0.0, 1.0);
        let c = e.map(srgb_to_linear);
        let (l, k) = (luma(c), amount * (1.0 - keep));
        c.map(|v| linear_to_srgb((v + (l - v) * k).max(0.0)))
    }))
}

/// 색상 변경(FilmCraft `ChangeToColor`): 색조가 시작 색상에 가까운 만큼 끝 색상 쪽으로 색조를 돌린다(채도·밝기는
/// 그대로).
fn change_to_color(fx: &Fx) -> Option<String> {
    let (from, to) = (unit(fx.value(0)), unit(fx.value(1)));
    let from_hue = grade::rgb_to_hsl(from[0], from[1], from[2])[0];
    let to_hue = grade::rgb_to_hsl(to[0], to[1], to[2])[0];
    if from_hue == to_hue {
        return None;
    }
    let (tol, soft) = (fx.real(2) as f32 / 100.0, fx.real(3) as f32 / 100.0 * 0.3 + 1e-4);
    let values: Vec<i32> = (0..4).map(|i| fx.value(i)).collect();
    Some(cube("change", values, |e| {
        let mut hsl = grade::rgb_to_hsl(e[0], e[1], e[2]);
        let w = 1.0 - ((hue_distance(hsl[0], from_hue) - tol) / soft).clamp(0.0, 1.0);
        hsl[0] = (hsl[0] + (to_hue - from_hue) * w).rem_euclid(1.0);
        grade::hsl_to_rgb(hsl[0], hsl[1], hsl[2]).map(|v| v.clamp(0.0, 1.0))
    }))
}

/// 색상 균형(FilmCraft `ColorBalance`): 휘도(인코딩한 값)로 나눈 그림자·중간 톤·밝은 영역의 무게만큼 채널마다 더하고,
/// 광도 유지면 휘도를 되돌린다.
fn color_balance(fx: &Fx) -> Option<String> {
    let shift = |i: usize| fx.real(i) as f32 / 100.0 * 0.25;
    if (0..9).all(|i| fx.value(i) == 0) {
        return None;
    }
    let (sh, md, hi) = ([0, 1, 2].map(shift), [3, 4, 5].map(shift), [6, 7, 8].map(shift));
    let preserve = fx.value(9) == 1;
    let values: Vec<i32> = (0..10).map(|i| fx.value(i)).collect();
    Some(cube("balance", values, |c| {
        let l = luma(c);
        let (ws, wh) = ((1.0 - l).powi(2), l.powi(2));
        let wm = (1.0 - ws - wh).max(0.0);
        let mut o = [0, 1, 2].map(|k| c[k] + sh[k] * ws + md[k] * wm + hi[k] * wh);
        if preserve {
            let d = l - luma(o);
            o = o.map(|v| v + d);
        }
        o.map(|v| v.clamp(0.0, 1.0))
    }))
}

/// 3방향 색상 교정기(FilmCraft `ThreeWay`): 휘도로 나눈 그림자·중간 톤·밝은 영역(합이 1)에 휠의 색(색조의 방향 ×
/// 균형)과 레벨을 더하고, 휘도 둘레로 채도를 곱한다.
fn three_way(fx: &Fx) -> Option<String> {
    let identity = [1, 2, 4, 5, 7, 8].iter().all(|i| fx.value(*i) == 0) && fx.value(13) == 1000;
    if identity {
        return None;
    }
    let wheel = |at: usize| {
        let h = (fx.real(at) as f32).rem_euclid(360.0) / 360.0;
        let c = grade::hsl_to_rgb(h, 1.0, 0.5);
        let m = (c[0] + c[1] + c[2]) / 3.0;
        let k = (fx.real(at + 1) as f32).clamp(0.0, 100.0) / 100.0 * 0.5;
        [
            (c[0] - m) * k,
            (c[1] - m) * k,
            (c[2] - m) * k,
            fx.real(at + 2) as f32 / 100.0 * 0.25,
        ]
    };
    let edges = |at: usize| {
        let t = (fx.real(at) as f32).clamp(0.0, 100.0) / 100.0;
        let s = (fx.real(at + 1) as f32).clamp(0.0, 100.0) / 100.0 * 0.5;
        ((t - s).clamp(0.0, 1.0), (t + s).clamp(0.0, 1.0))
    };
    let (sh, md, hi) = (wheel(0), wheel(3), wheel(6));
    let ((s0, s1), (h0, h1)) = (edges(9), edges(11));
    let sat = fx.real(13) as f32 / 100.0;
    let ramp = |l: f32, lo: f32, hi: f32| {
        let t = ((l - lo) / (hi - lo).max(1e-4)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let values: Vec<i32> = (0..14).map(|i| fx.value(i)).collect();
    Some(cube("threeway", values, |e| {
        let l = luma(e);
        let (ws, wh) = (1.0 - ramp(l, s0, s1), ramp(l, h0, h1));
        let wm = (1.0 - ws - wh).max(0.0);
        let total = ws + wm + wh;
        let (ws, wm, wh) = (ws / total, wm / total, wh / total);
        let level = sh[3] * ws + md[3] * wm + hi[3] * wh;
        let o = [0, 1, 2].map(|k| e[k] + sh[k] * ws + md[k] * wm + hi[k] * wh + level);
        let l2 = luma(o);
        o.map(|v| (l2 + (v - l2) * sat).clamp(0.0, 1.0))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `kind`의 기본값에서 `changes`(자리, 값)만 바꾼 효과의 64×36 그림용 필터(레거시도 함께 보려고 fx.rs의 것으로).
    fn chain(kind: FxKind, changes: &[(usize, i32)]) -> Option<String> {
        let mut fx = Fx::new(kind);
        for (i, v) in changes {
            fx.values[*i] = *v;
        }
        super::super::video(&fx, (64, 36), "bilinear", None)
    }

    /// 색 막대 한 장(64×36, 반투명한 곳이 있다)에 `chain`을 건 RGBA(LUT 폴더에서 FFmpeg를 돌린다).
    fn through(chain: &str) -> Vec<u8> {
        let tools = katarina_testkit::tools();
        std::fs::create_dir_all(crate::hdr::lut_dir()).unwrap();
        katarina_testkit::run(
            std::process::Command::new(&tools.ffmpeg)
                .current_dir(crate::hdr::lut_dir())
                .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi"])
                .args([
                    "-i",
                    "testsrc2=s=64x36:d=0.04,format=gbrap,geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='255-2*X'",
                ])
                .args([
                    "-filter_complex",
                    &format!("[0]{chain},format=rgba[out]"),
                    "-map",
                    "[out]",
                ])
                .args(["-frames:v", "1", "-f", "rawvideo", "pipe:1"]),
        )
    }

    #[test]
    fn every_chain_runs_on_a_transparent_picture() {
        let cases: &[(FxKind, &[(usize, i32)])] = &[
            (FxKind::Extract, &[]),
            (FxKind::Extract, &[(2, 300), (3, 1)]),
            (FxKind::ChannelBlur, &[(0, 50), (3, 40)]),
            (FxKind::ChannelBlur, &[(1, 50), (4, 1), (5, 2)]),
            (FxKind::ReduceInterlaceFlicker, &[(0, 150)]),
            (FxKind::AscCdl, &[(0, 2000), (9, 1500)]),
            (FxKind::AscCdl, &[(9, 4000)]),
            (FxKind::VideoLimiter, &[]),
            (FxKind::VideoLimiter, &[(3, 1)]),
            (FxKind::ChannelMix, &[(1, 500)]),
            (FxKind::ChannelMix, &[(3, 300), (12, 1)]),
            (FxKind::ColorPass, &[]),
            (FxKind::ColorPass, &[(2, 1)]),
            (FxKind::ColorReplace, &[]),
            (FxKind::ColorReplace, &[(1, 1)]),
            (FxKind::AlphaAdjust, &[(0, 500), (3, 1)]),
            (FxKind::LogoCutout, &[]),
            (FxKind::LogoCutout, &[(0, 2), (1, 0x336699), (5, 1)]),
            (FxKind::FindEdges, &[]),
            (FxKind::FindEdges, &[(0, 1), (1, 300)]),
            (FxKind::CineonConverter, &[]),
            (FxKind::CineonConverter, &[(0, 1)]),
            (FxKind::CineonConverter, &[(0, 2), (1, 80)]),
            (FxKind::ColorEmboss, &[]),
            (FxKind::LeaveColor, &[(0, 1000)]),
            (FxKind::ChangeToColor, &[]),
            (FxKind::ColorBalance, &[(0, 500), (9, 1)]),
            (FxKind::ThreeWayColorCorrector, &[(1, 500), (13, 1500)]),
            (FxKind::Median, &[(0, 2)]),
            (FxKind::Emboss, &[]),
            (FxKind::Emboss, &[(3, 500)]),
            (FxKind::DirectionalBlurLegacy, &[(1, 50)]),
            (FxKind::GaussianBlurLegacy, &[(0, 100)]),
            (FxKind::MosaicLegacy, &[]),
            (FxKind::NoiseLegacy, &[(0, 500)]),
        ];
        for (kind, changes) in cases {
            let chain = chain(*kind, changes).unwrap_or_else(|| panic!("{kind:?} {changes:?} does something"));
            assert_eq!(through(&chain).len(), 64 * 36 * 4, "{kind:?}: {chain}");
        }
    }

    #[test]
    fn neutral_values_do_nothing() {
        for (kind, changes) in [
            (FxKind::ChannelBlur, vec![(0, 6)]),
            (FxKind::ReduceInterlaceFlicker, vec![(0, 30)]),
            (FxKind::AscCdl, vec![]),
            (FxKind::VideoLimiter, vec![(1, 0)]),
            // 109 IRE에서 3 %의 무릎(1.057)은 1 위라 0–1의 색은 그대로다. 색차만 줄여도 그렇다.
            (FxKind::VideoLimiter, vec![(0, 9)]),
            (FxKind::VideoLimiter, vec![(2, 1)]),
            (FxKind::ChannelMix, vec![]),
            (FxKind::AlphaAdjust, vec![]),
            (FxKind::FindEdges, vec![(1, 1000)]),
            (FxKind::CineonConverter, vec![(0, 2)]),
            (FxKind::ColorEmboss, vec![(1, 0)]),
            (FxKind::ColorEmboss, vec![(3, 1000)]),
            (FxKind::LeaveColor, vec![]),
            (FxKind::ChangeToColor, vec![(1, 0xFF_0000)]),
            (FxKind::ColorBalance, vec![(9, 1)]),
            (FxKind::ThreeWayColorCorrector, vec![(0, 120), (9, 100)]),
            (FxKind::Median, vec![]),
            (FxKind::Emboss, vec![(3, 1000)]),
        ] {
            assert_eq!(chain(kind, &changes), None, "{kind:?} {changes:?}");
        }
    }

    #[test]
    fn colour_maps_bake_tables_named_by_their_values() {
        let file = |chain: &str| {
            chain
                .split("lut3d=file=")
                .nth(1)
                .unwrap()
                .split(':')
                .next()
                .unwrap()
                .to_string()
        };
        // 휘도 표는 하나다(추출과 색상 패스가 함께 쓴다).
        let extract = chain(FxKind::Extract, &[]).unwrap();
        assert!(extract.starts_with("lut3d=file=fx-luma-v1.cube:interp=tetrahedral,lutrgb=r='round(255*if(lte((gt(val,0.000000)*lt(val,255.000000)),"));
        assert_eq!(file(&chain(FxKind::ColorPass, &[]).unwrap()), "fx-luma-v1.cube");
        // 부드러움 10: 폭 0.0201, 반전.
        let soft = chain(FxKind::Extract, &[(2, 100), (3, 1)]).unwrap();
        assert!(soft.contains("(1-min(clip((val/255-0.000000)/0.020100,0,1),clip((1.000000-val/255)/0.020100,0,1)))"));
        for (kind, prefix, one, other) in [
            (FxKind::LeaveColor, "fx-leave-", (0, 1), (0, 2)),
            (FxKind::ChangeToColor, "fx-change-", (1, 0x00FF00), (1, 0x00FFFF)),
            (FxKind::ColorBalance, "fx-balance-", (0, 1), (0, 2)),
            (FxKind::ThreeWayColorCorrector, "fx-threeway-", (1, 1), (1, 2)),
            (FxKind::VideoLimiter, "fx-limit-", (0, 1), (0, 2)),
        ] {
            let first = chain(kind, &[one]).unwrap();
            assert!(file(&first).starts_with(prefix), "{first}");
            assert_ne!(file(&first), file(&chain(kind, &[other]).unwrap()), "{kind:?}");
        }
        // 색상 바꾸기: 바꿀 색이 같으면 같은 표, 단색이면 표 없이 그 색이다.
        let replace = chain(FxKind::ColorReplace, &[]).unwrap();
        assert!(replace.contains("lut3d=file=fx-replace-") && replace.ends_with("maskedmerge=planes=7"));
        assert_eq!(
            file(&replace),
            file(&chain(FxKind::ColorReplace, &[(0, 300), (2, 0x00FF00)]).unwrap())
        );
        assert!(
            chain(FxKind::ColorReplace, &[(1, 1)])
                .unwrap()
                .contains("lutrgb=r=0:g=0:b=255[fx")
        );
        // 색역 경고는 바뀐 정도를 따로 굽고 그 문턱을 넘는 곳을 경고 색상으로 칠한다.
        let warn = chain(FxKind::VideoLimiter, &[(3, 1), (4, 0x00FF00)]).unwrap();
        assert!(warn.contains("fx-limitw-") && warn.contains("lutrgb=r=0:g=255:b=0[") && warn.contains("gt(val,25)"));
    }

    #[test]
    fn channel_and_alpha_utilities() {
        // 채널 흐림: 빨강(평면 4)과 알파(평면 8)만, 곱한 투명도로, 그림 밖은 투명하다(반경의 3배 여백).
        let blur = chain(FxKind::ChannelBlur, &[(0, 400), (3, 200)]).unwrap();
        assert_eq!(
            blur,
            "pad=iw+120:ih+120:60:60:black@0,premultiply=inplace=1,gblur=sigma=20.000000:sigmaV=20.000000:planes=4,\
             gblur=sigma=10.000000:sigmaV=10.000000:planes=8,unpremultiply=inplace=1,crop=64:36:60:60"
        );
        let across = chain(FxKind::ChannelBlur, &[(2, 400), (4, 1), (5, 1)]).unwrap();
        assert_eq!(
            across,
            "premultiply=inplace=1,gblur=sigma=20.000000:sigmaV=0.001000:planes=2,unpremultiply=inplace=1"
        );
        assert_eq!(
            chain(FxKind::ReduceInterlaceFlicker, &[(0, 250)]).unwrap(),
            "gblur=sigma=0.001:sigmaV=2.500000"
        );
        // ASC CDL: 채널마다 lutrgb, 채도는 ±2 안이면 colorchannelmixer.
        let cdl = chain(FxKind::AscCdl, &[(0, 1500), (4, -100), (8, 2000), (9, 500)]).unwrap();
        assert!(cdl.starts_with("lutrgb=r='round(255*pow(clip(val/255*1.500000+0.000000,0,1),1.000000))':g='round(255*pow(clip(val/255*1.000000+-0.100000,0,1),1.000000))'"), "{cdl}");
        assert!(cdl.ends_with(",colorchannelmixer=rr=0.606300:rg=0.357600:rb=0.036100:gr=0.106300:gg=0.857600:gb=0.036100:br=0.106300:bg=0.357600:bb=0.536100"), "{cdl}");
        // 채널 혼합: 상수가 없으면 colorchannelmixer 하나, 있으면 불투명한 알파를 입력으로 쓴다.
        assert_eq!(
            chain(FxKind::ChannelMix, &[(1, 500)]).unwrap(),
            "colorchannelmixer=rr=1.000000:rg=0.500000:rb=0.000000:gr=0.000000:gg=1.000000:gb=0.000000:\
             br=0.000000:bg=0.000000:bb=1.000000"
        );
        // 단색은 빨강 줄(상수 포함)을 세 줄에 쓴다: 녹색 상수는 사라지고 빨강 상수가 모두에 붙는다.
        let constant = chain(FxKind::ChannelMix, &[(3, 250), (7, 500), (12, 1)]).unwrap();
        assert!(constant.contains("lutrgb=a=255,colorchannelmixer=rr=1.000000:rg=0.000000:rb=0.000000:gr=1.000000"));
        assert!(
            constant.contains(":ra=0.250000:ga=0.250000:ba=0.250000:aa=1"),
            "{constant}"
        );
        assert!(constant.ends_with("c3_mode=normal:c3_opacity=0"));
        // 알파 조정.
        assert_eq!(
            chain(FxKind::AlphaAdjust, &[(0, 500)]).unwrap(),
            "lutrgb=a='clip(round(val*0.500000),0,255)'"
        );
        assert_eq!(
            chain(FxKind::AlphaAdjust, &[(1, 1), (2, 1)]).unwrap(),
            "lutrgb=a='clip(round(0*1.000000),0,255)'"
        );
        assert!(
            chain(FxKind::AlphaAdjust, &[(3, 1)])
                .unwrap()
                .ends_with(":bb=0:ba=1,lutrgb=a=255")
        );
        // 로고 잘라내기: 흰 배경은 1 − 가장 작은 채널, 사용자 정의 색은 채널마다 남은 폭으로 나눈다.
        let logo = chain(FxKind::LogoCutout, &[]).unwrap();
        assert!(logo.starts_with("geq=r='st(0,1-min(min(r(X,Y),g(X,Y)),b(X,Y))/255);round(255*if(gt(ld(0),0.0001),clip(1.000000+(r(X,Y)/255-1.000000)/ld(0),0,1),r(X,Y)/255))'"));
        assert!(logo.ends_with(
            ":a='st(0,1-min(min(r(X,Y),g(X,Y)),b(X,Y))/255);alpha(X,Y)*clip((ld(0)-0.050000)/0.095000,0,1)'"
        ));
        let custom = chain(FxKind::LogoCutout, &[(0, 2), (1, 0x000000), (5, 1)]).unwrap();
        assert!(custom.contains("if(gte(r(X,Y)/255,0.000000),(r(X,Y)/255-0.000000)/1.000000,0)"));
        assert!(
            custom.starts_with("geq=r='r(X,Y)'") && custom.contains("alpha(X,Y)*(1-clip("),
            "{custom}"
        );
    }

    #[test]
    fn stylize_and_conversion_chains() {
        // 가장자리 찾기: 16비트 선형 빛, 곱한 투명도의 휘도에 소벨, 반전하지 않으면 뒤집고, 원본과 섞어 인코딩.
        let edges = chain(FxKind::FindEdges, &[(1, 250)]).unwrap();
        assert!(edges.starts_with(TO_LINEAR16) && edges.ends_with(FROM_LINEAR16));
        assert!(edges.contains("sobel=planes=7,lutrgb=r=negval:g=negval:b=negval["));
        assert!(edges.contains("blend=c0_opacity=0.750000:c1_opacity=0.750000:c2_opacity=0.750000:c3_opacity=0,"));
        assert!(!chain(FxKind::FindEdges, &[(0, 1)]).unwrap().contains("negval"));
        // 색상 엠보스(45°, 부조 1): (0.71, −0.71)의 두 표본, linearlight로 더한다.
        let color = chain(FxKind::ColorEmboss, &[]).unwrap();
        assert!(
            color.contains("g='round(32767.5+1.000000*(g(X+(0.707107),Y+(-0.707107))-g(X-(0.707107),Y-(-0.707107))))'"),
            "{color}"
        );
        assert!(
            color.contains(
                "blend=c0_mode=linearlight:c1_mode=linearlight:c2_mode=linearlight:c3_mode=normal:c3_opacity=0"
            )
        );
        // 원본과 섞으면 그만큼 원래 그림과 섞는다.
        assert!(
            chain(FxKind::ColorEmboss, &[(3, 400)])
                .unwrap()
                .ends_with("c0_opacity=0.600000:c1_opacity=0.600000:c2_opacity=0.600000:c3_opacity=0")
        );
        // 엠보스(45°, 부조 1.8, 대비 100): 가운데 회색 + 휘도 차 × 2.
        let emboss = chain(FxKind::Emboss, &[]).unwrap();
        assert!(emboss.contains("round(65535*clip(0.5+(g(X+(1.272792),Y+(-1.272792))-g(X-(1.272792),Y-(-1.272792)))/65535*2.000000,0,1))"), "{emboss}");
        assert!(emboss.ends_with(":a='alpha(X,Y)',colorchannelmixer=rr=0:rg=1:bb=0:bg=1,format=gbrap"));
        // Cineon 변환기: 로그 → 선형(롤오프 20), 선형 → 로그, 로그 → 로그.
        let log = chain(FxKind::CineonConverter, &[]).unwrap();
        assert!(
            log.contains("pow(10,(val/255*1023-685.000000000000)*0.003333333333)")
                && log.contains("if(gt(ld(0),0.921568627451)")
        );
        assert!(
            chain(FxKind::CineonConverter, &[(0, 1)])
                .unwrap()
                .contains("log(max(pow(ld(0),1.700000000000)")
        );
        assert!(
            chain(FxKind::CineonConverter, &[(0, 2), (3, 700)])
                .unwrap()
                .contains("/605.000000000000*590+95)/1023")
        );
        assert_eq!(chain(FxKind::Median, &[(0, 3)]).unwrap(), "median=radius=3");
    }

    #[test]
    fn legacy_aliases_share_the_current_effects_chains() {
        let both = |legacy: FxKind, base: FxKind, legacy_values: &[(usize, i32)], base_values: &[(usize, i32)]| {
            let unlabelled = |c: String| {
                let mut out = String::new();
                let mut rest = c.as_str();
                while let Some(at) = rest.find("[fx") {
                    out.push_str(&rest[..at + 3]);
                    rest = rest[at + 3..].trim_start_matches(|ch: char| ch.is_ascii_digit());
                }
                out + rest
            };
            assert_eq!(
                chain(legacy, legacy_values).map(unlabelled),
                chain(base, base_values).map(unlabelled),
                "{legacy:?}"
            );
        };
        both(
            FxKind::DirectionalBlurLegacy,
            FxKind::DirectionalBlur,
            &[(0, 450), (1, 50)],
            &[(0, 450), (1, 50)],
        );
        // 가우시안 흐림(레거시)은 가장자리 픽셀을 반복하지 않는 가우시안 흐림이다.
        both(
            FxKind::GaussianBlurLegacy,
            FxKind::GaussianBlur,
            &[(0, 100), (1, 2)],
            &[(0, 100), (1, 2), (2, 0)],
        );
        // 모자이크(레거시)는 부드러움 0, 노이즈(레거시)는 그레인 1.
        both(FxKind::MosaicLegacy, FxKind::Mosaic, &[(0, 7)], &[(0, 7), (3, 0)]);
        both(
            FxKind::NoiseLegacy,
            FxKind::Noise,
            &[(0, 300), (1, 0)],
            &[(0, 300), (1, 0), (3, 1)],
        );
        assert_eq!(chain(FxKind::GaussianBlurLegacy, &[]), None);
    }
}
