//! 이미지 시퀀스 읽기: 장마다 읽을 파일과 그 길이를 FFmpeg의 concat 목록(`ffconcat`)으로 써 두고 그 목록을 연다.
//! 빠진 장은 앞 장의 파일을 한 번 더 적는다([`katarina_core::image_sequence::frame_paths`]). 장 `k`가 시작하는
//! 시각은 `k / 프레임 레이트`를 마이크로초로 반올림한 값이라 긴 시퀀스에서도 어긋남이 쌓이지 않고, 파일마다 사진
//! 읽기의 프레임 레이트를 원본의 것으로 주어 시간 단위가 장 하나가 된다(주지 않으면 25fps 격자로 반올림된다).

use std::fmt::Write as _;
use std::hash::{Hash, Hasher};
use std::io;
use std::path::PathBuf;

use katarina_core::MediaInfo;
use katarina_core::image_sequence::frame_paths;

use crate::hdr;

/// `info`(이미지 시퀀스)의 concat 목록을 작업 폴더에 쓰고 그 경로를 돌려준다. 같은 목록이 있으면 다시 쓰지 않는다.
pub(crate) fn list(info: &MediaInfo) -> io::Result<PathBuf> {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (&info.path, info.frame_count, &info.image_sequence, info.frame_rate).hash(&mut h);
    let name = format!("graphic-sequence-{:016x}.ffconcat", h.finish());
    hdr::write_lut(&name, || text(info))?;
    Ok(hdr::lut_dir().join(name))
}

/// 목록의 내용.
fn text(info: &MediaInfo) -> String {
    let rate = info.frame_rate;
    // 장 `k`가 시작하는 시각(마이크로초).
    let at = |k: i64| -> i64 {
        let n = i128::from(k) * i128::from(rate.den()) * 1_000_000;
        let d = i128::from(rate.num());
        ((2 * n + d) / (2 * d)) as i64
    };
    let mut out = String::from("ffconcat version 1.0\n");
    for (k, path) in frame_paths(info).iter().enumerate() {
        let k = k as i64;
        let us = at(k + 1) - at(k);
        let quoted = path.to_string_lossy().replace('\'', r"'\''");
        let _ = writeln!(
            out,
            "file '{quoted}'\noption framerate {}/{}\nduration {}.{:06}",
            rate.num(),
            rate.den(),
            us / 1_000_000,
            us % 1_000_000
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    use katarina_core::image_sequence::ImageSequence;
    use katarina_core::{FrameRate, MediaKind};

    #[test]
    fn the_list_repeats_the_frame_before_a_gap_and_keeps_exact_times() {
        let info = MediaInfo {
            path: PathBuf::from("/d/it's_0001.png"),
            kind: MediaKind::Movie,
            frame_rate: FrameRate::new(30_000, 1001).unwrap(),
            frame_count: 4,
            video: None,
            audio: None,
            notices: Vec::new(),
            timecode: None,
            synthetic: None,
            identity: None,
            image_sequence: Some(ImageSequence { missing: vec![2] }),
        };
        // 장 파일은 이 시스템의 구분자로 이어 붙인다(Windows에서는 `\`). 작은따옴표 안이라 그대로 읽힌다.
        let file = |n: u32| {
            let path = Path::new("/d").join(format!("it's_{n:04}.png"));
            path.to_str().unwrap().replace('\'', r"'\''")
        };
        let entry = |n: u32, us: u32| format!("file '{}'\noption framerate 30000/1001\nduration 0.{us:06}\n", file(n));
        assert_eq!(
            text(&info),
            format!(
                "ffconcat version 1.0\n{}{}{}{}",
                entry(1, 33_367),
                entry(2, 33_366),
                entry(2, 33_367),
                entry(4, 33_367)
            )
        );
    }
}
