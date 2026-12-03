//! 시간 모델.
//!
//! 진실의 원천은 정수 프레임 인덱스와 유리수 프레임레이트다. 초 단위
//! 부동소수점은 화면 표시에만 쓴다.
//!
//! - 프레임 `n`은 시각 `n × den / num`초에 시작해 한 프레임 동안 표시된다.
//! - 구간은 항상 `[in, out)`으로 끝점을 제외한다.
//! - 다른 단위(마이크로초, 오디오 샘플)로 바꿀 때는 구간 길이가 아니라
//!   **경계 프레임**을 변환한다. 경계마다 한 번만 반올림하므로 컷을 아무리
//!   반복해도 오차가 쌓이지 않는다.

/// 시퀀스 타임라인 위의 프레임 위치(편집 결과 기준).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SeqFrame(pub i64);

/// 원본 미디어 안의 프레임 위치(소스 기준). [`SeqFrame`]과 섞어 쓰지 않는다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SrcFrame(pub i64);

/// 초당 `num / den` 프레임. 항상 기약분수이고 0이 아니다.
/// 29.97fps는 `30000/1001`로 보존한다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FrameRate {
    num: u32,
    den: u32,
}

impl FrameRate {
    pub fn new(num: u32, den: u32) -> Option<Self> {
        if num == 0 || den == 0 {
            return None;
        }
        let g = gcd(num, den);
        Some(Self {
            num: num / g,
            den: den / g,
        })
    }

    pub fn num(self) -> u32 {
        self.num
    }

    pub fn den(self) -> u32 {
        self.den
    }

    /// 화면 표시용 근삿값. 편집 계산에는 쓰지 않는다.
    pub fn as_f64(self) -> f64 {
        f64::from(self.num) / f64::from(self.den)
    }

    /// 프레임 경계 `frame`의 시각을 `1 / units_per_second`초 단위로 바꾼다.
    /// 가장 가까운 정수로 반올림하고, 정확히 중간이면 올린다.
    pub fn frame_to_units(self, frame: i64, units_per_second: u64) -> i64 {
        let n = i128::from(frame) * i128::from(self.den) * i128::from(units_per_second);
        let d = i128::from(self.num);
        (2 * n + d).div_euclid(2 * d) as i64
    }

    /// 주어진 시각(`1 / units_per_second`초 단위)에 표시 중인 프레임, 즉
    /// `floor(시각 × fps)`.
    pub fn units_to_frame(self, units: i64, units_per_second: u64) -> i64 {
        let n = i128::from(units) * i128::from(self.num);
        let d = i128::from(self.den) * i128::from(units_per_second);
        n.div_euclid(d) as i64
    }

    /// 프레임 경계에 대응하는 오디오 샘플 인덱스.
    ///
    /// 컷 지점의 오디오는 이 값에서 잘린다. 프레임 경계가 샘플 사이에
    /// 떨어지면(예: 29.97fps·48kHz는 프레임당 1601.6샘플) 가까운 샘플로
    /// 반올림하므로 경계 하나의 오차는 최대 0.5샘플이다.
    pub fn sample_at_frame(self, frame: i64, sample_rate: u32) -> i64 {
        self.frame_to_units(frame, u64::from(sample_rate))
    }
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ntsc() -> FrameRate {
        FrameRate::new(30000, 1001).unwrap()
    }

    #[test]
    fn rejects_zero_and_reduces() {
        assert!(FrameRate::new(0, 1).is_none());
        assert!(FrameRate::new(30, 0).is_none());
        let r = FrameRate::new(60000, 2002).unwrap();
        assert_eq!((r.num(), r.den()), (30000, 1001));
        assert_eq!(FrameRate::new(30, 1).unwrap(), FrameRate::new(60, 2).unwrap());
    }

    #[test]
    fn ntsc_is_kept_as_a_rational() {
        let r = ntsc();
        // 30000프레임은 정확히 1001초다. 29.97로 근사하면 이 값이 어긋난다.
        assert_eq!(r.frame_to_units(30000, 1), 1001);
        assert_eq!(r.frame_to_units(30000, 1_000_000), 1_001_000_000);
        // 한 프레임은 33366.67µs → 33367.
        assert_eq!(r.frame_to_units(1, 1_000_000), 33_367);
        // 세 프레임은 정확히 100100µs.
        assert_eq!(r.frame_to_units(3, 1_000_000), 100_100);
    }

    #[test]
    fn integer_rates_convert_exactly() {
        let r = FrameRate::new(30, 1).unwrap();
        assert_eq!(r.frame_to_units(120, 1_000_000), 4_000_000);
        assert_eq!(r.sample_at_frame(120, 48_000), 192_000);
        assert_eq!(r.units_to_frame(4_000_000, 1_000_000), 120);
        assert_eq!(r.units_to_frame(3_999_999, 1_000_000), 119);
    }

    #[test]
    fn rounding_is_half_up() {
        // 24fps·44.1kHz는 프레임당 1837.5샘플.
        let r = FrameRate::new(24, 1).unwrap();
        assert_eq!(r.sample_at_frame(1, 44_100), 1838);
        assert_eq!(r.sample_at_frame(2, 44_100), 3675);
        assert_eq!(r.sample_at_frame(3, 44_100), 5513);
    }

    #[test]
    fn time_to_frame_is_floor() {
        let r = ntsc();
        // 프레임 1은 1601.6번째 샘플에서 시작한다.
        assert_eq!(r.units_to_frame(0, 48_000), 0);
        assert_eq!(r.units_to_frame(1601, 48_000), 0);
        assert_eq!(r.units_to_frame(1602, 48_000), 1);
        // 5프레임은 정확히 8008샘플.
        assert_eq!(r.units_to_frame(8007, 48_000), 4);
        assert_eq!(r.units_to_frame(8008, 48_000), 5);
    }

    #[test]
    fn sample_boundaries_never_drift() {
        let r = ntsc();
        let sr = 48_000;
        // 경계 기준: 프레임 하나짜리 구간을 3만 개 이어 붙여도 합이 정확하다.
        let mut total = 0;
        for f in 0..30_000 {
            let len = r.sample_at_frame(f + 1, sr) - r.sample_at_frame(f, sr);
            assert!(len == 1601 || len == 1602, "frame {f}: {len}");
            total += len;
        }
        assert_eq!(total, r.sample_at_frame(30_000, sr));
        assert_eq!(total, 1001 * 48_000);
        // 구간 길이를 따로 반올림해 더하는 방식은 같은 조건에서 12000샘플(0.25초) 어긋난다.
        let naive = 30_000 * r.sample_at_frame(1, sr);
        assert_eq!(naive - total, 12_000);
    }

    #[test]
    fn every_boundary_is_within_half_a_sample() {
        let r = ntsc();
        for f in 0..5_000_i64 {
            let exact = f as f64 * 1001.0 * 48_000.0 / 30_000.0;
            let got = r.sample_at_frame(f, 48_000) as f64;
            assert!((got - exact).abs() <= 0.5 + 1e-6, "frame {f}");
        }
    }
}
