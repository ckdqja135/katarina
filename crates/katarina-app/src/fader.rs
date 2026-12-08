//! 페이더 눈금(FilmCraft `crates/ui-egui/src/panels/mixer.rs`의 `TAPER`): 오디오 트랙 믹서의 페이더, 타임라인의
//! 볼륨 선과 트랙 키프레임 줄이 함께 쓴다. dB와 0(아래)–1(위) 자리 사이를 조각마다 선형으로 잇는다.

/// 페이더의 범위(dB). −96 dB 이하는 −∞(무음)이다.
pub const RANGE: (f64, f64) = (-96.0, 15.0);

/// (dB, 0–1 자리).
const TAPER: [(f64, f64); 10] = [
    (-96.0, 0.0),
    (-60.0, 0.05),
    (-40.0, 0.14),
    (-30.0, 0.24),
    (-20.0, 0.38),
    (-12.0, 0.52),
    (-6.0, 0.64),
    (0.0, 0.76),
    (6.0, 0.88),
    (15.0, 1.0),
];

/// dB 값의 페이더 자리.
pub fn db_to_pos(db: f64) -> f64 {
    let db = db.clamp(RANGE.0, RANGE.1);
    for w in TAPER.windows(2) {
        let ((d0, p0), (d1, p1)) = (w[0], w[1]);
        if db <= d1 {
            return p0 + (db - d0) / (d1 - d0) * (p1 - p0);
        }
    }
    1.0
}

/// 페이더 자리의 dB 값. −95.5 dB 이하는 −96 dB(−∞)로 붙인다.
pub fn pos_to_db(pos: f64) -> f64 {
    let pos = pos.clamp(0.0, 1.0);
    for w in TAPER.windows(2) {
        let ((d0, p0), (d1, p1)) = (w[0], w[1]);
        if pos <= p1 {
            let db = d0 + (pos - p0) / (p1 - p0) * (d1 - d0);
            return if db <= RANGE.0 + 0.5 { RANGE.0 } else { db };
        }
    }
    RANGE.1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fader_taper_round_trips() {
        for db in [-96.0, -50.0, -12.0, -3.0, 0.0, 4.5, 15.0] {
            assert!((pos_to_db(db_to_pos(db)) - db).abs() < 1e-9, "{db}");
        }
        assert_eq!(db_to_pos(0.0), 0.76);
        assert_eq!(db_to_pos(-200.0), 0.0);
        // 맨 아래 가까이는 −∞로 붙는다.
        assert_eq!(pos_to_db(db_to_pos(-95.6)), -96.0);
    }
}
