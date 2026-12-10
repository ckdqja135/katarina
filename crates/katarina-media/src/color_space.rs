//! 푸티지 해석으로 고른 색 공간([`ColorSpace`])의 신호를 SDR BT.709로 바꾸는 계산. [`crate::hdr`]가 이것으로
//! 3D LUT를 만든다.
//!
//! FilmCraft의 `filmcraft-color`(`spaces.rs`의 원색과 색 공간, `log.rs`의 카메라 로그 곡선, `transform.rs`의
//! `InputTransform`, MIT/Apache-2.0)를 옮겼다. 시퀀스가 Rec. 709이고 미디어 자동 톤 매핑이 켜진 경우다: 곡선을
//! 풀어 선형 빛을 구하고, 원색을 BT.709로 옮긴다(3×3 행렬, 모든 원색의 흰색은 D65). 로그는 곡선의 최대 밝기에서
//! BT.2390으로 톤 매핑한 뒤 카메라 색역을 부드럽게 줄이고(ACES 기준 색역 압축), 광색역 SDR은 색역 밖의 색만 휘도
//! 쪽으로 채도를 줄인다. 곡선 공식은 제조사들이 공개한 문서를 따른다(FilmCraft와 같다).
//!
//! 파일의 범위는 알지 못하므로 카메라 원본이 대개 그렇듯 비디오 범위(64–940)로 본다.

use katarina_core::{ColorSpace, Hdr};

use crate::hdr::{REFERENCE_WHITE_NITS, desaturate_into_gamut};

type Mat3 = [[f64; 3]; 3];

/// 로그의 톤 매핑에 쓰는 원본 최대 밝기의 상한(cd/m²): BT.2390의 무릎이 18% 회색보다 위에서 시작하게 한다.
const LOG_PEAK_NITS: f64 = 4000.0;
const D65: [f64; 2] = [0.3127, 0.3290];

/// 원색 묶음(모두 D65). 이름은 제조사가 붙인 것이다(S-Gamut3, V-Gamut …).
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gamut {
    Bt709,
    Bt2020,
    P3D65,
    SGamut3Cine,
    SGamut3,
    VGamut,
    CinemaGamut,
    Awg3,
    Awg4,
    DGamut,
    FGamutC,
}

impl Gamut {
    /// R, G, B의 (x, y).
    fn primaries(self) -> [[f64; 2]; 3] {
        match self {
            Gamut::Bt709 => [[0.640, 0.330], [0.300, 0.600], [0.150, 0.060]],
            Gamut::Bt2020 => [[0.708, 0.292], [0.170, 0.797], [0.131, 0.046]],
            Gamut::P3D65 => [[0.680, 0.320], [0.265, 0.690], [0.150, 0.060]],
            Gamut::SGamut3Cine => [[0.766, 0.275], [0.225, 0.800], [0.089, -0.087]],
            Gamut::SGamut3 => [[0.730, 0.280], [0.140, 0.855], [0.100, -0.050]],
            Gamut::VGamut => [[0.730, 0.280], [0.165, 0.840], [0.100, -0.030]],
            Gamut::CinemaGamut => [[0.740, 0.270], [0.170, 1.140], [0.080, -0.100]],
            Gamut::Awg3 => [[0.6840, 0.3130], [0.2210, 0.8480], [0.0861, -0.1020]],
            Gamut::Awg4 => [[0.7347, 0.2653], [0.1424, 0.8576], [0.0991, -0.0308]],
            Gamut::DGamut => [[0.71, 0.31], [0.21, 0.88], [0.09, -0.08]],
            Gamut::FGamutC => [[0.7347, 0.2653], [0.0263, 0.9737], [0.1173, -0.0224]],
        }
    }

    /// RGB → CIE XYZ(흰색의 Y = 1). SMPTE RP 177.
    fn to_xyz(self) -> Mat3 {
        let xyz = |c: [f64; 2]| [c[0] / c[1], 1.0, (1.0 - c[0] - c[1]) / c[1]];
        let p = self.primaries();
        let (r, g, b) = (xyz(p[0]), xyz(p[1]), xyz(p[2]));
        let m = [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]];
        let s = mul_vec(&inverse(&m), xyz(D65));
        m.map(|row| [row[0] * s[0], row[1] * s[1], row[2] * s[2]])
    }
}

fn mul(a: &Mat3, b: &Mat3) -> Mat3 {
    let mut o = [[0.0; 3]; 3];
    for (i, row) in o.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    o
}

fn mul_vec(m: &Mat3, v: [f64; 3]) -> [f64; 3] {
    m.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
}

fn inverse(m: &Mat3) -> Mat3 {
    let [[a, b, c], [d, e, f], [g, h, i]] = *m;
    let k = 1.0 / (a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g));
    [
        [(e * i - f * h) * k, (c * h - b * i) * k, (b * f - c * e) * k],
        [(f * g - d * i) * k, (a * i - c * g) * k, (c * d - a * f) * k],
        [(d * h - e * g) * k, (b * g - a * h) * k, (a * e - b * d) * k],
    ]
}

/// 카메라 로그 곡선. 이름은 제조사가 붙인 것이다(S-Log3, V-Log …).
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Log {
    SLog3,
    VLog,
    CLog2,
    CLog3,
    LogC3,
    LogC4,
    AppleLog,
    DLog,
    FLog,
    FLog2,
}

/// 신호가 빛이 되는 방법.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Curve {
    /// 디스플레이 기준 SDR(BT.709·sRGB): sRGB 곡선으로 푼다(FilmCraft와 같다).
    Sdr,
    Linear,
    Log(Log),
}

fn gamut(space: ColorSpace) -> Gamut {
    use ColorSpace as C;
    match space {
        C::Rec709 | C::Srgb | C::Linear709 => Gamut::Bt709,
        C::Rec2020 | C::Rec2100Pq | C::Rec2100Hlg | C::AppleLog | C::FLogFGamut | C::FLog2FGamut => Gamut::Bt2020,
        C::P3D65 => Gamut::P3D65,
        C::SLog3SGamut3Cine => Gamut::SGamut3Cine,
        C::SLog3SGamut3 => Gamut::SGamut3,
        C::VLogVGamut => Gamut::VGamut,
        C::CLog2CinemaGamut | C::CLog3CinemaGamut => Gamut::CinemaGamut,
        C::LogC3Awg3 => Gamut::Awg3,
        C::LogC4Awg4 => Gamut::Awg4,
        C::DLogDGamut => Gamut::DGamut,
        C::FLog2CFGamutC => Gamut::FGamutC,
    }
}

/// HLG·PQ는 [`crate::hdr`]가 다룬다(`None`).
fn curve(space: ColorSpace) -> Option<Curve> {
    use ColorSpace as C;
    Some(match space {
        C::Rec709 | C::Srgb | C::Rec2020 | C::P3D65 => Curve::Sdr,
        C::Linear709 => Curve::Linear,
        C::Rec2100Pq | C::Rec2100Hlg => return None,
        C::SLog3SGamut3Cine | C::SLog3SGamut3 => Curve::Log(Log::SLog3),
        C::VLogVGamut => Curve::Log(Log::VLog),
        C::CLog2CinemaGamut => Curve::Log(Log::CLog2),
        C::CLog3CinemaGamut => Curve::Log(Log::CLog3),
        C::LogC3Awg3 => Curve::Log(Log::LogC3),
        C::LogC4Awg4 => Curve::Log(Log::LogC4),
        C::AppleLog => Curve::Log(Log::AppleLog),
        C::DLogDGamut => Curve::Log(Log::DLog),
        C::FLogFGamut => Curve::Log(Log::FLog),
        C::FLog2FGamut | C::FLog2CFGamutC => Curve::Log(Log::FLog2),
    })
}

impl Log {
    /// 공식이 쓰는 정규화가 "IRE"(비디오 범위: 코드 64 → 0, 940 → 1)인지. 아니면 10비트 코드값 / 1023이다.
    fn ire(self) -> bool {
        matches!(self, Log::CLog2 | Log::CLog3 | Log::AppleLog)
    }

    /// 디코더가 낸 값(비디오 범위 안의 0~1) → 장면 선형 반사율(18% 회색 = 0.18).
    fn decode(self, v: f64) -> f64 {
        let y = if self.ire() { v } else { (64.0 + 876.0 * v) / 1023.0 };
        match self {
            Log::SLog3 => slog3(y),
            Log::VLog => vlog(y),
            Log::CLog2 => clog2(y),
            Log::CLog3 => clog3(y),
            Log::LogC3 => logc3(y),
            Log::LogC4 => logc4(y),
            Log::AppleLog => apple_log(y),
            Log::DLog => dlog(y),
            Log::FLog => fujifilm(&FLOG, y),
            Log::FLog2 => fujifilm(&FLOG2, y),
        }
    }

    /// 가장 큰 신호(코드 1023, 비디오 범위의 값으로는 (1023 − 64) / 876)의 장면 선형 값: 톤 매핑의 원본 최대 밝기.
    fn peak_linear(self) -> f64 {
        self.decode((1023.0 - 64.0) / 876.0)
    }
}

// Sony, "Technical Summary for S-Gamut3.Cine/S-Log3 and S-Gamut3/S-Log3" (2014).
fn slog3(y: f64) -> f64 {
    if y >= 171.210_294_692_9 / 1023.0 {
        10f64.powf((y * 1023.0 - 420.0) / 261.5) * (0.18 + 0.01) - 0.01
    } else {
        (y * 1023.0 - 95.0) * 0.011_25 / (171.210_294_692_9 - 95.0)
    }
}

// Panasonic, "V-Log/V-Gamut Reference Manual" (2014).
fn vlog(y: f64) -> f64 {
    if y < 0.181 {
        (y - 0.125) / 5.6
    } else {
        10f64.powf((y - 0.598_206) / 0.241_514) - 0.008_73
    }
}

// Canon, "Canon Log Gamma Curves" (2018): IRE → 반사율 / 0.9.
fn clog2(y: f64) -> f64 {
    let x = if y < 0.092_864_125 {
        -(10f64.powf((0.092_864_125 - y) / 0.241_360_77) - 1.0) / 87.099_375_46
    } else {
        (10f64.powf((y - 0.092_864_125) / 0.241_360_77) - 1.0) / 87.099_375_46
    };
    x * 0.9
}

fn clog3(y: f64) -> f64 {
    let x = if y < 0.097_465_473 {
        -(10f64.powf((0.127_839_01 - y) / 0.367_268_45) - 1.0) / 14.983_25
    } else if y <= 0.152_778_91 {
        (y - 0.125_122_19) / 1.975_479_8
    } else {
        (10f64.powf((y - 0.122_405_37) / 0.367_268_45) - 1.0) / 14.983_25
    };
    x * 0.9
}

// ARRI, "ALEXA Log C Curve — Usage in VFX" (2017), EI 800, 장면 선형.
fn logc3(t: f64) -> f64 {
    let (cut, a, b, c, d, e, f) = (
        0.010_591, 5.555_556, 0.052_272, 0.247_190, 0.385_537, 5.367_655, 0.092_809,
    );
    if t > e * cut + f {
        (10f64.powf((t - d) / c) - b) / a
    } else {
        (t - f) / e
    }
}

// ARRI, "ARRI LogC4 Logarithmic Color Space — Specification" (2022).
fn logc4(y: f64) -> f64 {
    let a = (2f64.powi(18) - 16.0) / 117.45;
    let b = (1023.0 - 95.0) / 1023.0;
    let c = 95.0 / 1023.0;
    let s = (7.0 * std::f64::consts::LN_2 * 2f64.powf(7.0 - 14.0 * c / b)) / (a * b);
    let t = (2f64.powf(14.0 * (-c / b) + 6.0) - 64.0) / a;
    if y >= 0.0 {
        (2f64.powf(14.0 * (y - c) / b + 6.0) - 64.0) / a
    } else {
        y * s + t
    }
}

// Apple, "Apple Log Profile" (2023).
fn apple_log(p: f64) -> f64 {
    let (r0, rt, c, beta, gamma, delta) = (
        -0.056_410_88,
        0.01,
        47.287_112_36,
        0.009_640_52,
        0.085_504_79,
        0.693_369_45,
    );
    if p >= c * (rt - r0) * (rt - r0) {
        2f64.powf((p - delta) / gamma) - beta
    } else if p >= 0.0 {
        (p / c).sqrt() + r0
    } else {
        r0
    }
}

// DJI, "White Paper on D-Log and D-Gamut of DJI Cinema Color System" (2017).
fn dlog(y: f64) -> f64 {
    if y <= 0.14 {
        (y - 0.0929) / 6.025
    } else {
        (10f64.powf(3.896_16 * y - 2.277_52) - 0.0108) / 0.9892
    }
}

// Fujifilm, "GFX ETERNA Technical Guide - White Paper" v1.01: F-Log, F-Log2(F-Log2 C도 같은 곡선).
struct Fujifilm {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    e: f64,
    f: f64,
    cut: f64,
}

const FLOG: Fujifilm = Fujifilm {
    a: 0.555_556,
    b: 0.009_468,
    c: 0.344_676,
    d: 0.790_453,
    e: 8.735_631,
    f: 0.092_864,
    cut: 0.100_537_775_223_865,
};
const FLOG2: Fujifilm = Fujifilm {
    a: 5.555_556,
    b: 0.064_829,
    c: 0.245_281,
    d: 0.384_316,
    e: 8.799_461,
    f: 0.092_864,
    cut: 0.100_686_685_370_811,
};

fn fujifilm(k: &Fujifilm, y: f64) -> f64 {
    if y >= k.cut {
        10f64.powf((y - k.d) / k.c) / k.a - k.b / k.a
    } else {
        (y - k.f) / k.e
    }
}

fn srgb_decode(v: f64) -> f64 {
    if v <= 0.040_45 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// 색역 밖의 색(행렬을 지나 음수가 된 성분)을 무채색 축 쪽으로 성분마다 거리를 줄여 끌어들인다(ACES 기준 색역
/// 압축: 문턱 0.8, 한계 1.25, 지수 1.2). 경계의 80% 안쪽 색은 그대로다.
fn gamut_compress(c: [f64; 3]) -> [f64; 3] {
    const TH: f64 = 0.8;
    const LIM: f64 = 1.25;
    const P: f64 = 1.2;
    let ach = c[0].max(c[1]).max(c[2]);
    if ach <= 1e-9 {
        return c.map(|v| v.max(0.0));
    }
    let s = (LIM - TH) / (((LIM - TH) / (1.0 - TH)).powf(P) - 1.0).powf(1.0 / P);
    c.map(|v| {
        let d = (ach - v) / ach;
        if d < TH {
            return v;
        }
        let x = (d - TH) / s;
        ach - (TH + s * x / (1.0 + x.powf(P)).powf(1.0 / P)) * ach
    })
}

/// `space`의 신호(R'G'B', 0~1) → 선형 SDR BT.709 RGB(1 = SDR 흰색). `tone_map`이 아니면 로그의 밝은 부분을 줄이지
/// 않는다(SDR 흰색을 넘는 밝기는 잘린다).
pub(crate) fn to_sdr_linear(space: ColorSpace, signal: [f64; 3], tone_map: bool) -> [f64; 3] {
    let Some(curve) = curve(space) else {
        let hdr = match space {
            ColorSpace::Rec2100Hlg => Hdr::Hlg,
            _ => Hdr::Pq {
                peak_nits: crate::hdr::DEFAULT_PQ_PEAK_NITS,
            },
        };
        return crate::hdr::to_sdr_linear(hdr, signal);
    };
    let linear = signal.map(|v| match curve {
        Curve::Sdr => srgb_decode(v),
        Curve::Linear => v,
        Curve::Log(log) => log.decode(v),
    });
    let from = gamut(space);
    let mut c = if from == Gamut::Bt709 {
        linear
    } else {
        mul_vec(&mul(&inverse(&Gamut::Bt709.to_xyz()), &from.to_xyz()), linear)
    };
    if let Curve::Log(log) = curve {
        let peak = (log.peak_linear() * REFERENCE_WHITE_NITS).clamp(REFERENCE_WHITE_NITS, LOG_PEAK_NITS);
        if tone_map {
            c = crate::hdr::tone_map(c, peak);
        }
        if from != Gamut::Bt709 {
            c = gamut_compress(c);
        }
    }
    desaturate_into_gamut(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_LOGS: [Log; 10] = [
        Log::SLog3,
        Log::VLog,
        Log::CLog2,
        Log::CLog3,
        Log::LogC3,
        Log::LogC4,
        Log::AppleLog,
        Log::DLog,
        Log::FLog,
        Log::FLog2,
    ];

    /// 제조사 문서의 기준점(10비트 코드값): 18% 회색이 놓이는 코드를 풀면 0.18이 된다.
    #[test]
    fn log_curves_decode_their_published_grey_points() {
        let video = |code: f64| (code - 64.0) / 876.0;
        let close = |a: f64, b: f64, what: &str| assert!((a - b).abs() < 0.003, "{what}: {a} vs {b}");
        close(Log::SLog3.decode(video(420.0)), 0.18, "S-Log3 18%");
        close(Log::SLog3.decode(video(95.0)), 0.0, "S-Log3 0%");
        close(Log::VLog.decode(video(433.0)), 0.18, "V-Log 18%");
        close(Log::LogC3.decode(video(400.0)), 0.18, "LogC3 18%");
        close(Log::LogC4.decode(video(0.278_4 * 1023.0)), 0.18, "LogC4 18%");
        close(Log::FLog.decode(video(470.0)), 0.18, "F-Log 18%");
        close(Log::FLog2.decode(video(400.0)), 0.18, "F-Log2 18%");
        // Canon과 Apple은 IRE로 적는다: Canon Log 3의 18%는 34.3 IRE.
        close(Log::CLog3.decode(0.343), 0.18, "Canon Log 3 18%");
        // 곡선은 늘 오르고, 맨 위의 빛은 흰색보다 밝다.
        for log in ALL_LOGS {
            let mut last = f64::NEG_INFINITY;
            for i in 0..=100 {
                let x = log.decode(f64::from(i) / 100.0);
                assert!(x > last, "{log:?} at {i}");
                last = x;
            }
            assert!(log.peak_linear() > 1.0, "{log:?}");
        }
    }

    #[test]
    fn sdr_spaces_keep_neutrals_and_bring_wide_colours_into_gamut() {
        for space in [
            ColorSpace::Rec709,
            ColorSpace::Srgb,
            ColorSpace::Rec2020,
            ColorSpace::P3D65,
        ] {
            for v in [0.0, 0.25, 0.5, 1.0] {
                let out = to_sdr_linear(space, [v; 3], true);
                let want = srgb_decode(v);
                assert!(out.iter().all(|c| (c - want).abs() < 1e-6), "{space:?} {v}: {out:?}");
            }
        }
        // Rec. 2020의 순수한 초록은 BT.709 밖이다: 음수 없이 초록으로 남는다.
        let green = to_sdr_linear(ColorSpace::Rec2020, [0.0, 1.0, 0.0], true);
        assert!(
            green.iter().all(|c| *c >= 0.0) && green[1] > green[0] && green[1] > green[2],
            "{green:?}"
        );
        // 선형은 곡선 없이 그대로다.
        assert_eq!(to_sdr_linear(ColorSpace::Linear709, [0.18; 3], true), [0.18; 3]);
    }

    #[test]
    fn log_footage_puts_mid_grey_below_white_and_keeps_colours_in_gamut() {
        let video = |code: f64| (code - 64.0) / 876.0;
        let grey = to_sdr_linear(ColorSpace::SLog3SGamut3Cine, [video(420.0); 3], true);
        // 톤 매핑의 무릎은 18% 회색 위에서 시작한다.
        assert!(grey.iter().all(|c| (c - 0.18).abs() < 0.01), "{grey:?}");
        for space in ColorSpace::ALL {
            for signal in [
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
                [1.0; 3],
                [0.6, 0.3, 0.1],
            ] {
                let out = to_sdr_linear(space, signal, true);
                assert!(
                    out.iter().all(|c| c.is_finite() && *c >= 0.0),
                    "{space:?} {signal:?}: {out:?}"
                );
            }
        }
    }
}
