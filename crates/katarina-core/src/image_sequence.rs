//! 이미지 시퀀스: 번호 붙은 사진들(`shot_0001.png`, `shot_0002.png`, …)을 한 영상으로 읽는다(FilmCraft와 같다).
//!
//! - [`Numbered`]는 파일 이름을 마지막 숫자 묶음에서 나눈다. [`frames`]는 고른 파일의 번호부터 폴더에 있는 가장 큰
//!   번호까지를 장으로 세고, 빠진 번호를 적는다.
//! - [`MediaInfo::path`]는 첫 장이다. 장 `k`는 첫 장 번호 + `k`의 파일이고, 빠진 장은 앞 장을 보여 준다
//!   ([`frame_paths`]).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::MediaInfo;

/// 이미지 시퀀스로 읽을 수 있는 사진 파일의 확장자.
pub const STILL_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "tif", "tiff", "bmp", "webp", "gif"];

/// 이보다 긴 시퀀스는 번호가 잘못 붙은 것이다(이름의 날짜 따위, FilmCraft와 같다).
pub(crate) const MAX_FRAMES: u64 = 1_000_000;

/// 원본이 이미지 시퀀스일 때의 정보([`MediaInfo::image_sequence`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ImageSequence {
    /// 가져올 때 없던 장(첫 장부터 센 순번, 오름차순). 그 자리에는 앞 장을 보여 준다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<i64>,
}

/// 번호가 붙은 파일 이름: `<prefix><숫자><suffix>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Numbered {
    pub prefix: String,
    pub number: u64,
    /// 적힌 숫자의 자릿수(0으로 채운 폭).
    pub digits: usize,
    /// 숫자 뒤의 모든 것(확장자 포함).
    pub suffix: String,
}

impl Numbered {
    /// 파일 이름의 확장자 앞 부분에서 마지막 숫자 묶음을 찾는다. 숫자가 없거나 사진 파일이 아니면 `None`.
    pub fn parse(path: &Path) -> Option<Numbered> {
        let name = path.file_name()?.to_str()?;
        let ext_at = name.rfind('.').filter(|&i| i > 0)?;
        let ext = name[ext_at + 1..].to_ascii_lowercase();
        if !STILL_EXTENSIONS.contains(&ext.as_str()) {
            return None;
        }
        let stem = &name[..ext_at];
        let end = stem.rfind(|c: char| c.is_ascii_digit())? + 1;
        let start = stem[..end].trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let digits = &stem[start..end];
        if digits.len() > 18 {
            return None;
        }
        Some(Numbered {
            prefix: stem[..start].to_string(),
            number: digits.parse().ok()?,
            digits: digits.len(),
            suffix: name[end..].to_string(),
        })
    }

    /// 번호 `n`의 파일 이름(폴더 없이).
    pub fn file_name(&self, n: u64) -> String {
        format!("{}{:0w$}{}", self.prefix, n, self.suffix, w = self.digits)
    }

    /// 같은 시퀀스의 파일 이름이면 그 번호(앞뒤가 같고, 자릿수가 첫 파일과 같거나 0 없이 더 길다).
    pub fn number_of(&self, file_name: &str) -> Option<u64> {
        let mid = file_name.strip_prefix(&self.prefix)?.strip_suffix(&self.suffix)?;
        if mid.is_empty() || !mid.bytes().all(|b| b.is_ascii_digit()) || mid.len() > 18 {
            return None;
        }
        // 모든 번호가 첫 번호의 폭이거나, 0 없이 더 넓다(채운 폭을 넘거나, 채우지 않은 번호가 9, 99…를 넘는 것).
        if mid.len() != self.digits && (mid.len() < self.digits || mid.starts_with('0')) {
            return None;
        }
        mid.parse().ok()
    }
}

/// `first`가 속한 시퀀스의 장 수와 빠진 장: `first`의 번호부터 `names`(같은 폴더의 파일 이름들) 가운데 가장 큰
/// 번호까지.
pub fn frames<S: AsRef<str>>(first: &Numbered, names: &[S]) -> (i64, Vec<i64>) {
    let mut numbers: Vec<u64> = names
        .iter()
        .filter_map(|n| first.number_of(n.as_ref()))
        .filter(|&n| n >= first.number && n - first.number < MAX_FRAMES)
        .collect();
    numbers.push(first.number);
    numbers.sort_unstable();
    numbers.dedup();
    let span = (numbers[numbers.len() - 1] - first.number + 1) as i64;
    let mut missing = Vec::new();
    let mut next = 0;
    for n in numbers {
        let k = (n - first.number) as i64;
        missing.extend(next..k);
        next = k + 1;
    }
    (span, missing)
}

/// 이미지 시퀀스의 장마다 읽을 파일: 빠진 장은 그 앞의 장. 이미지 시퀀스가 아니면 빈 목록.
pub fn frame_paths(info: &MediaInfo) -> Vec<PathBuf> {
    let (Some(sequence), Some(first)) = (&info.image_sequence, Numbered::parse(&info.path)) else {
        return Vec::new();
    };
    let folder = info.path.parent().unwrap_or(Path::new(""));
    let mut paths = Vec::with_capacity(info.frame_count.max(0) as usize);
    let mut missing = sequence.missing.iter().peekable();
    let mut shown = info.path.clone();
    for k in 0..info.frame_count.max(1) {
        if missing.next_if_eq(&&k).is_none() {
            shown = folder.join(first.file_name(first.number + k as u64));
        }
        paths.push(shown.clone());
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbered_names_split_at_the_last_digits() {
        let n = Numbered::parse(Path::new("/a/shot2_0009.PNG")).unwrap();
        assert_eq!(
            n,
            Numbered {
                prefix: "shot2_".into(),
                number: 9,
                digits: 4,
                suffix: ".PNG".into()
            }
        );
        assert_eq!(n.file_name(10), "shot2_0010.PNG");
        assert_eq!(n.file_name(12345), "shot2_12345.PNG");
        assert_eq!(n.number_of("shot2_0011.PNG"), Some(11));
        assert_eq!(n.number_of("shot2_10000.PNG"), Some(10000), "past the padding");
        assert_eq!(n.number_of("shot2_011.PNG"), None, "other padding");
        assert_eq!(n.number_of("shot2_0011.png"), None, "other suffix");
        assert_eq!(n.number_of("other_0011.PNG"), None);
        assert!(Numbered::parse(Path::new("/a/plain.png")).is_none(), "no digits");
        assert!(Numbered::parse(Path::new("/a/clip_0001.mp4")).is_none(), "not a still");
        // 채우지 않은 번호는 9 다음에 10이다.
        let n = Numbered::parse(Path::new("f_9.jpg")).unwrap();
        assert_eq!(n.number_of("f_10.jpg"), Some(10));
        assert_eq!(n.number_of("f_010.jpg"), None);
    }

    #[test]
    fn frames_run_from_the_chosen_number_to_the_highest_with_gaps_noted() {
        let first = Numbered::parse(Path::new("s_0002.png")).unwrap();
        let names = [
            "s_0001.png",
            "s_0002.png",
            "s_0003.png",
            "s_0005.png",
            "s_0007.png",
            "x_0009.png",
        ];
        assert_eq!(frames(&first, &names), (6, vec![2, 4]));
        assert_eq!(frames(&first, &["s_0002.png"]), (1, vec![]));

        let info = MediaInfo {
            path: PathBuf::from("/d/s_0002.png"),
            kind: crate::MediaKind::Movie,
            frame_rate: crate::FrameRate::new(25, 1).unwrap(),
            frame_count: 6,
            video: None,
            audio: None,
            notices: Vec::new(),
            timecode: None,
            synthetic: None,
            identity: None,
            image_sequence: Some(ImageSequence { missing: vec![2, 4] }),
        };
        let shown: Vec<String> = frame_paths(&info)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            shown,
            [
                "s_0002.png",
                "s_0003.png",
                "s_0003.png",
                "s_0005.png",
                "s_0005.png",
                "s_0007.png"
            ]
        );
    }

    #[test]
    fn a_project_with_an_impossibly_long_sequence_is_damaged() {
        let info = MediaInfo {
            path: PathBuf::from("/d/s_0001.png"),
            kind: crate::MediaKind::Movie,
            frame_rate: crate::FrameRate::new(25, 1).unwrap(),
            frame_count: MAX_FRAMES as i64,
            video: Some(crate::VideoStreamInfo {
                hdr: None,
                interlaced: false,
                pixel_aspect: None,
                index: 0,
                codec: "png".into(),
                width: 64,
                height: 64,
                pix_fmt: "rgb24".into(),
                color_space: None,
            }),
            audio: None,
            notices: Vec::new(),
            timecode: None,
            synthetic: None,
            identity: None,
            image_sequence: Some(ImageSequence::default()),
        };
        let mut project = crate::Project::new();
        project.apply(crate::EditCommand::Import(info)).unwrap();
        let json = project.to_json();
        assert!(crate::Project::from_json(&json).is_ok());
        let long = json.replace("\"frame_count\": 1000000", "\"frame_count\": 9223372036854775807");
        assert_ne!(long, json);
        assert!(matches!(
            crate::Project::from_json(&long),
            Err(crate::ProjectFileError::Damaged(_))
        ));
    }
}
